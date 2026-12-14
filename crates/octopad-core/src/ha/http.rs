//! The only place that touches the HTTP library ([ADR 0012](../../../../docs/decisions/0012-ureq-http.md)).

use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
}

/// One request. `bearer` is sent as `Authorization: Bearer ...`; it is never
/// printed (see the `Debug` impl).
pub struct Request<'a> {
    pub method: Method,
    pub url: &'a str,
    pub bearer: Option<&'a str>,
    /// A JSON body; sent with `Content-Type: application/json`.
    pub body: Option<Vec<u8>>,
    /// Limit for the whole call, connect included.
    pub timeout: Duration,
    /// Refuse plain HTTP, also after a redirect.
    pub https_only: bool,
    pub user_agent: Option<&'a str>,
}

impl std::fmt::Debug for Request<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Request")
            .field("method", &self.method)
            .field("url", &self.url)
            .field("bearer", &self.bearer.map(|_| "<redacted>"))
            .field("body_len", &self.body.as_ref().map(Vec::len))
            .field("timeout", &self.timeout)
            .finish()
    }
}

/// Any answer from the server, including 4xx and 5xx.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HttpError {
    /// The call ran out of time.
    Timeout,
    /// Anything else: DNS, refused connection, TLS, malformed URL.
    Other(String),
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Timeout => write!(f, "timed out"),
            Self::Other(text) => write!(f, "{text}"),
        }
    }
}

pub trait Http: Send + Sync {
    fn send(&self, request: Request<'_>) -> Result<Response, HttpError>;

    /// Like `send`, but hands the body to `sink` piece by piece instead of
    /// keeping it in memory. A sink that returns `Err` stops the transfer; its
    /// text comes back as `HttpError::Other`. Returns the status.
    fn download(
        &self,
        request: Request<'_>,
        sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<u16, HttpError>;
}

/// The real thing.
pub struct UreqHttp;

impl Http for UreqHttp {
    fn send(&self, request: Request<'_>) -> Result<Response, HttpError> {
        let agent = agent_for(&request);
        let result = match request.method {
            Method::Get => {
                let mut call = agent.get(request.url);
                if let Some(agent_name) = request.user_agent {
                    call = call.header("User-Agent", agent_name);
                }
                if let Some(token) = request.bearer {
                    call = call.header("Authorization", format!("Bearer {token}"));
                }
                call.call()
            }
            Method::Post => {
                let mut call = agent
                    .post(request.url)
                    .header("Content-Type", "application/json");
                if let Some(token) = request.bearer {
                    call = call.header("Authorization", format!("Bearer {token}"));
                }
                call.send(request.body.unwrap_or_default())
            }
        };
        match result {
            Ok(mut response) => {
                let status = response.status().as_u16();
                let body = response
                    .body_mut()
                    .with_config()
                    .limit(32 * 1024 * 1024)
                    .read_to_vec()
                    .map_err(classify)?;
                Ok(Response { status, body })
            }
            Err(error) => Err(classify(error)),
        }
    }

    fn download(
        &self,
        request: Request<'_>,
        sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<u16, HttpError> {
        use std::io::Read;
        let agent = agent_for(&request);
        let mut call = agent.get(request.url);
        if let Some(agent_name) = request.user_agent {
            call = call.header("User-Agent", agent_name);
        }
        let mut response = call.call().map_err(classify)?;
        let status = response.status().as_u16();
        let mut reader = response.body_mut().as_reader();
        let mut block = vec![0u8; 64 * 1024];
        loop {
            let read = reader
                .read(&mut block)
                .map_err(|error| HttpError::Other(error.to_string()))?;
            if read == 0 {
                break;
            }
            sink(&block[..read]).map_err(HttpError::Other)?;
        }
        Ok(status)
    }
}

fn agent_for(request: &Request<'_>) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(request.timeout))
        .http_status_as_error(false)
        .https_only(request.https_only)
        .build()
        .into()
}

fn classify(error: ureq::Error) -> HttpError {
    match error {
        ureq::Error::Timeout(_) => HttpError::Timeout,
        other => HttpError::Other(other.to_string()),
    }
}

#[cfg(test)]
pub mod fake {
    //! A scripted server for tests.
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    /// What the fake saw, without the token.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Seen {
        pub method: Method,
        pub url: String,
        pub had_bearer: bool,
        pub body: Option<String>,
        pub timeout: Duration,
        pub https_only: bool,
    }

    type Reply = Result<Response, HttpError>;

    #[derive(Default)]
    pub struct FakeHttp {
        replies: Mutex<VecDeque<Reply>>,
        /// Answers for a URL suffix, tried before the plain queue; use them when
        /// two threads call at once and the order is not fixed.
        routes: Mutex<Vec<(String, VecDeque<Reply>)>>,
        pub seen: Mutex<Vec<Seen>>,
    }

    impl FakeHttp {
        pub fn reply(&self, status: u16, body: &str) -> &Self {
            self.replies.lock().unwrap().push_back(Ok(Response {
                status,
                body: body.as_bytes().to_vec(),
            }));
            self
        }
        pub fn route(&self, suffix: &str, status: u16, body: &str) -> &Self {
            self.route_reply(
                suffix,
                Ok(Response {
                    status,
                    body: body.as_bytes().to_vec(),
                }),
            )
        }
        pub fn route_bytes(&self, suffix: &str, status: u16, body: Vec<u8>) -> &Self {
            self.route_reply(suffix, Ok(Response { status, body }))
        }

        pub fn route_fail(&self, suffix: &str, error: HttpError) -> &Self {
            self.route_reply(suffix, Err(error))
        }
        fn route_reply(&self, suffix: &str, reply: Reply) -> &Self {
            let mut routes = self.routes.lock().unwrap();
            match routes.iter_mut().find(|(s, _)| s == suffix) {
                Some((_, queue)) => queue.push_back(reply),
                None => routes.push((suffix.to_string(), VecDeque::from([reply]))),
            }
            self
        }
        pub fn fail(&self, error: HttpError) -> &Self {
            self.replies.lock().unwrap().push_back(Err(error));
            self
        }
        pub fn seen(&self) -> Vec<Seen> {
            self.seen.lock().unwrap().clone()
        }
    }

    impl Http for FakeHttp {
        fn download(
            &self,
            request: Request<'_>,
            sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
        ) -> Result<u16, HttpError> {
            let reply = self.send(request)?;
            // Small pieces, so progress and cancellation have something to bite on.
            for piece in reply.body.chunks(7) {
                sink(piece).map_err(HttpError::Other)?;
            }
            Ok(reply.status)
        }

        fn send(&self, request: Request<'_>) -> Result<Response, HttpError> {
            self.seen.lock().unwrap().push(Seen {
                method: request.method,
                url: request.url.to_string(),
                had_bearer: request.bearer.is_some(),
                body: request
                    .body
                    .as_ref()
                    .map(|b| String::from_utf8_lossy(b).into_owned()),
                timeout: request.timeout,
                https_only: request.https_only,
            });
            let routed = {
                let mut routes = self.routes.lock().unwrap();
                routes
                    .iter_mut()
                    .find(|(suffix, queue)| {
                        request.url.ends_with(suffix.as_str()) && !queue.is_empty()
                    })
                    .and_then(|(_, queue)| queue.pop_front())
            };
            if let Some(reply) = routed {
                return reply;
            }
            self.replies
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(Err(HttpError::Other("no scripted reply".into())))
        }
    }
}
