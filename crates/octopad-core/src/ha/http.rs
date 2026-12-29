//! The only place that touches the HTTP library ([ADR 0012](../../../../docs/decisions/0012-ureq-http.md)).

use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }

    pub fn parse(text: &str) -> Self {
        match text.trim().to_ascii_uppercase().as_str() {
            "GET" => Self::Get,
            "PUT" => Self::Put,
            "PATCH" => Self::Patch,
            "DELETE" => Self::Delete,
            _ => Self::Post,
        }
    }
}

/// One request. `bearer` is sent as `Authorization: Bearer ...`; it and all
/// custom header values and URL query strings are never printed (see `Debug`).
pub struct Request<'a> {
    pub method: Method,
    pub url: &'a str,
    pub bearer: Option<&'a str>,
    pub headers: &'a [(String, String)],
    /// Request body; `Content-Type: application/json` is added when no custom
    /// Content-Type header is supplied and a body is sent (or method is POST).
    pub body: Option<Vec<u8>>,
    /// Limit for the whole call, connect included.
    pub timeout: Duration,
    /// Refuse plain HTTP, also after a redirect.
    pub https_only: bool,
    pub user_agent: Option<&'a str>,
}

impl std::fmt::Debug for Request<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let header_names: Vec<&str> = self.headers.iter().map(|(k, _)| k.as_str()).collect();
        let redacted_url = crate::actions::url::redact_url_query(self.url);
        f.debug_struct("Request")
            .field("method", &self.method)
            .field("url", &redacted_url)
            .field("bearer", &self.bearer.map(|_| "<redacted>"))
            .field("headers", &header_names)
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

/// Fallback HTTP client for tests that do not inject a fake server.
pub struct NoHttp;

impl Http for NoHttp {
    fn send(&self, _: Request<'_>) -> Result<Response, HttpError> {
        Err(HttpError::Other("HTTP client unavailable".into()))
    }

    fn download(
        &self,
        _: Request<'_>,
        _: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<u16, HttpError> {
        Err(HttpError::Other("HTTP client unavailable".into()))
    }
}

/// The real thing.
pub struct UreqHttp;

impl Http for UreqHttp {
    fn send(&self, request: Request<'_>) -> Result<Response, HttpError> {
        let agent = agent_for(&request);
        let has_content_type = request
            .headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("content-type"));
        let result = match request.method {
            Method::Get => {
                let mut call = agent.get(request.url);
                if let Some(agent_name) = request.user_agent {
                    call = call.header("User-Agent", agent_name);
                }
                if let Some(token) = request.bearer {
                    call = call.header("Authorization", format!("Bearer {token}"));
                }
                for (name, value) in request.headers {
                    call = call.header(name.as_str(), value.as_str());
                }
                call.call()
            }
            Method::Delete => {
                let mut call = agent.delete(request.url);
                if let Some(agent_name) = request.user_agent {
                    call = call.header("User-Agent", agent_name);
                }
                if let Some(token) = request.bearer {
                    call = call.header("Authorization", format!("Bearer {token}"));
                }
                for (name, value) in request.headers {
                    call = call.header(name.as_str(), value.as_str());
                }
                call.call()
            }
            Method::Post => {
                let mut call = agent.post(request.url);
                if let Some(agent_name) = request.user_agent {
                    call = call.header("User-Agent", agent_name);
                }
                if !has_content_type {
                    call = call.header("Content-Type", "application/json");
                }
                if let Some(token) = request.bearer {
                    call = call.header("Authorization", format!("Bearer {token}"));
                }
                for (name, value) in request.headers {
                    call = call.header(name.as_str(), value.as_str());
                }
                call.send(request.body.unwrap_or_default())
            }
            Method::Put => {
                let mut call = agent.put(request.url);
                if let Some(agent_name) = request.user_agent {
                    call = call.header("User-Agent", agent_name);
                }
                if !has_content_type && request.body.is_some() {
                    call = call.header("Content-Type", "application/json");
                }
                if let Some(token) = request.bearer {
                    call = call.header("Authorization", format!("Bearer {token}"));
                }
                for (name, value) in request.headers {
                    call = call.header(name.as_str(), value.as_str());
                }
                call.send(request.body.unwrap_or_default())
            }
            Method::Patch => {
                let mut call = agent.patch(request.url);
                if let Some(agent_name) = request.user_agent {
                    call = call.header("User-Agent", agent_name);
                }
                if !has_content_type && request.body.is_some() {
                    call = call.header("Content-Type", "application/json");
                }
                if let Some(token) = request.bearer {
                    call = call.header("Authorization", format!("Bearer {token}"));
                }
                for (name, value) in request.headers {
                    call = call.header(name.as_str(), value.as_str());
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

    /// What the fake saw, without the bearer token.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Seen {
        pub method: Method,
        pub url: String,
        pub had_bearer: bool,
        pub headers: Vec<(String, String)>,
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
                headers: request.headers.to_vec(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn read_http_request(
        stream: &mut std::net::TcpStream,
    ) -> (String, Vec<(String, String)>, String) {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        let header_end = loop {
            let n = stream.read(&mut chunk).unwrap();
            assert!(n > 0, "unexpected EOF reading headers");
            buf.extend_from_slice(&chunk[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos;
            }
        };
        let header_text = String::from_utf8_lossy(&buf[..header_end]).into_owned();
        let mut lines = header_text.lines();
        let request_line = lines.next().unwrap_or_default().to_string();
        let mut headers = Vec::new();
        let mut content_len = 0usize;
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                let key = k.trim().to_ascii_lowercase();
                let val = v.trim().to_string();
                if key == "content-length" {
                    content_len = val.parse().unwrap_or(0);
                }
                headers.push((key, val));
            }
        }
        let body_start = header_end + 4;
        while buf.len() < body_start + content_len {
            let n = stream.read(&mut chunk).unwrap();
            assert!(n > 0, "unexpected EOF reading body");
            buf.extend_from_slice(&chunk[..n]);
        }
        let body = String::from_utf8_lossy(&buf[body_start..body_start + content_len]).into_owned();
        (request_line, headers, body)
    }

    #[test]
    fn ureq_http_sends_all_methods_custom_headers_and_bodies_over_loopback() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for _ in 0..5 {
                let (mut stream, _) = listener.accept().unwrap();
                seen.push(read_http_request(&mut stream));
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                );
            }
            seen
        });

        let http = UreqHttp;
        let base = format!("http://{addr}/hook");
        let custom = vec![
            ("X-API-Key".to_string(), "topsecret".to_string()),
            ("X-Custom".to_string(), "octo".to_string()),
        ];

        for (method, body) in [
            (Method::Get, None),
            (Method::Post, Some(br#"{"a":1}"#.to_vec())),
            (Method::Put, Some(br#"{"on":true}"#.to_vec())),
            (Method::Patch, Some(br#"{"b":2}"#.to_vec())),
            (Method::Delete, None),
        ] {
            let res = http
                .send(Request {
                    method,
                    url: &base,
                    bearer: None,
                    headers: &custom,
                    body,
                    timeout: Duration::from_secs(3),
                    https_only: false,
                    user_agent: Some("OctoPad-Test"),
                })
                .unwrap();
            assert_eq!(res.status, 200);
            assert_eq!(res.body, b"ok");
        }

        let seen = server.join().unwrap();
        let methods: Vec<&str> = seen
            .iter()
            .map(|(line, _, _)| line.split_whitespace().next().unwrap())
            .collect();
        assert_eq!(methods, ["GET", "POST", "PUT", "PATCH", "DELETE"]);
        for (_, headers, _) in &seen {
            assert!(headers.contains(&("x-api-key".into(), "topsecret".into())));
            assert!(headers.contains(&("x-custom".into(), "octo".into())));
        }
        assert_eq!(seen[1].2, r#"{"a":1}"#);
        assert_eq!(seen[2].2, r#"{"on":true}"#);
        assert_eq!(seen[3].2, r#"{"b":2}"#);
        assert!(
            seen[1]
                .1
                .contains(&("content-type".into(), "application/json".into()))
        );
        assert!(
            seen[2]
                .1
                .contains(&("content-type".into(), "application/json".into()))
        );
        assert!(
            seen[3]
                .1
                .contains(&("content-type".into(), "application/json".into()))
        );

        // Verify Debug redacts custom header values and query strings.
        let dbg = format!(
            "{:?}",
            Request {
                method: Method::Post,
                url: "https://example.com/hook?token=supersecret",
                bearer: Some("bearertok"),
                headers: &custom,
                body: None,
                timeout: Duration::from_secs(3),
                https_only: true,
                user_agent: None,
            }
        );
        assert!(!dbg.contains("topsecret"), "header value leaked: {dbg}");
        assert!(!dbg.contains("supersecret"), "query string leaked: {dbg}");
        assert!(!dbg.contains("bearertok"), "bearer token leaked: {dbg}");
        assert!(dbg.contains("X-API-Key"), "header name missing: {dbg}");
    }
}
