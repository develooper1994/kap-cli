//! HTTP access to the public KAP website: a paced, retrying client ([`KapClient`]),
//! the serialized-Java-`byte[]` unwrapper ([`unwrap_java_bytes`]) and one function per
//! public endpoint ([`api`]). Port of `kapetl/client.py` and `kapetl/api.py`.
//!
//! The client is `Send + Sync`: all methods take `&self`, so one client can be shared
//! between threads (requests are still paced globally).
//!
//! Tests run offline through [`mock::MockTransport`] and [`mock::RecordingSleeper`].
//!
//! Part of [kapetl](https://github.com/develooper1994/kap-cli). Its Rust API serves the `kapetl`
//! command and Python package and may change in any release; the stable interfaces are the
//! command line, the database schema and the Python API (README, "Kararlılık").

pub mod api;
mod client;
mod java;
pub mod mock;

pub use client::{
    segment, ClientBuilder, HttpRequest, HttpResponse, KapClient, KapError, Lang, Sleeper,
    Transport, TransportError, UreqTransport, BASE_URL, USER_AGENT, WAF_HINT,
};
pub use java::unwrap_java_bytes;
