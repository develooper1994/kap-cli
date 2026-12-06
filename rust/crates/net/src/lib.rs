//! HTTP access to the public KAP website: a paced, retrying client ([`KapClient`]),
//! the serialized-Java-`byte[]` unwrapper ([`unwrap_java_bytes`]) and one function per
//! public endpoint ([`api`]). Port of `kapetl/client.py` and `kapetl/api.py`.
//!
//! The client is `Send + Sync`: all methods take `&self`, so one client can be shared
//! between threads (requests are still paced globally).
//!
//! Tests run offline through [`mock::MockTransport`] and [`mock::RecordingSleeper`].

pub mod api;
mod client;
mod java;
pub mod mock;

pub use client::{
    segment, ClientBuilder, HttpRequest, HttpResponse, KapClient, KapError, Lang, Sleeper,
    Transport, TransportError, UreqTransport, BASE_URL, USER_AGENT, WAF_HINT,
};
pub use java::unwrap_java_bytes;
