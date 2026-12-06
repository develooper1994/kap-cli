//! Fake transport and sleeper for offline tests.

use std::collections::VecDeque;
use std::io::Cursor;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;

use crate::client::{HttpRequest, HttpResponse, Sleeper, Transport, TransportError};

/// One scripted outcome of a request.
#[derive(Debug, Clone)]
pub enum MockOutcome {
    Response {
        status: u16,
        content_type: String,
        body: Vec<u8>,
        retry_after: Option<String>,
    },
    Network(String),
}

impl MockOutcome {
    /// 200 `application/json`.
    pub fn json(body: &str) -> Self {
        Self::bytes("application/json", body.as_bytes().to_vec())
    }
    /// 200 with the given content type.
    pub fn bytes(content_type: &str, body: Vec<u8>) -> Self {
        Self::Response {
            status: 200,
            content_type: content_type.into(),
            body,
            retry_after: None,
        }
    }
    /// 200 `text/html`.
    pub fn html(body: &str) -> Self {
        Self::bytes("text/html", body.as_bytes().to_vec())
    }
    /// Error status with an empty body.
    pub fn status(status: u16) -> Self {
        Self::Response {
            status,
            content_type: "text/plain".into(),
            body: Vec::new(),
            retry_after: None,
        }
    }
    /// Error status with a `Retry-After` header.
    pub fn status_retry_after(status: u16, retry_after: &str) -> Self {
        Self::Response {
            status,
            content_type: "text/plain".into(),
            body: Vec::new(),
            retry_after: Some(retry_after.into()),
        }
    }
    /// Connection-level failure.
    pub fn network(message: &str) -> Self {
        Self::Network(message.into())
    }
}

#[derive(Default)]
struct Inner {
    outcomes: VecDeque<MockOutcome>,
    requests: Vec<HttpRequest>,
}

/// Scripted [`Transport`]: pops one [`MockOutcome`] per request (an empty queue answers
/// `200 application/json []`) and records every request. Clones share state.
#[derive(Clone, Default)]
pub struct MockTransport {
    inner: Arc<Mutex<Inner>>,
}

impl MockTransport {
    pub fn new() -> Self {
        Self::default()
    }
    /// Queue outcomes.
    pub fn with(self, outcomes: impl IntoIterator<Item = MockOutcome>) -> Self {
        self.inner.lock().unwrap().outcomes.extend(outcomes);
        self
    }
    /// Queue one outcome.
    pub fn push(&self, outcome: MockOutcome) {
        self.inner.lock().unwrap().outcomes.push_back(outcome);
    }
    /// All requests seen so far.
    pub fn requests(&self) -> Vec<HttpRequest> {
        self.inner.lock().unwrap().requests.clone()
    }
    /// URLs of all requests seen so far.
    pub fn urls(&self) -> Vec<String> {
        self.inner
            .lock()
            .unwrap()
            .requests
            .iter()
            .map(|r| r.url.clone())
            .collect()
    }
    /// Request `index`'s body decoded as JSON (panics when absent; for tests).
    pub fn body_json(&self, index: usize) -> Value {
        let g = self.inner.lock().unwrap();
        serde_json::from_slice(
            g.requests[index]
                .body
                .as_deref()
                .expect("request had no body"),
        )
        .expect("body is not JSON")
    }
    /// Raw body of request `index`.
    pub fn body_text(&self, index: usize) -> Option<String> {
        let g = self.inner.lock().unwrap();
        g.requests[index]
            .body
            .as_ref()
            .map(|b| String::from_utf8_lossy(b).into_owned())
    }
}

impl Transport for MockTransport {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let mut g = self.inner.lock().unwrap();
        g.requests.push(request.clone());
        match g
            .outcomes
            .pop_front()
            .unwrap_or_else(|| MockOutcome::json("[]"))
        {
            MockOutcome::Network(m) => Err(TransportError(m)),
            MockOutcome::Response {
                status,
                content_type,
                body,
                retry_after,
            } => Ok(HttpResponse {
                status,
                content_type,
                retry_after,
                body: Box::new(Cursor::new(body)),
            }),
        }
    }
}

/// Records requested sleeps instead of sleeping.
#[derive(Clone, Default)]
pub struct RecordingSleeper {
    sleeps: Arc<Mutex<Vec<Duration>>>,
}

impl RecordingSleeper {
    pub fn new() -> Self {
        Self::default()
    }
    /// A [`Sleeper`] for `ClientBuilder::sleeper`.
    pub fn sleeper(&self) -> Sleeper {
        let sleeps = self.sleeps.clone();
        Arc::new(move |d| sleeps.lock().unwrap().push(d))
    }
    /// Recorded durations.
    pub fn durations(&self) -> Vec<Duration> {
        self.sleeps.lock().unwrap().clone()
    }
    /// Recorded durations in whole seconds.
    pub fn seconds(&self) -> Vec<u64> {
        self.durations().iter().map(Duration::as_secs).collect()
    }
}
