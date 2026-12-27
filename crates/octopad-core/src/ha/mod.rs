//! Home Assistant: HTTP client, credentials, entity list.
//!
//! Everything blocks; callers run it on their own thread
//! ([ADR 0004](../../../../docs/decisions/0004-synchronous-core.md),
//! [ADR 0012](../../../../docs/decisions/0012-ureq-http.md)).

pub mod client;
pub mod config;
pub mod entities;
pub mod http;
pub mod live;
pub mod runtime;
pub mod service_fields;
