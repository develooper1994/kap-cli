use std::fmt::Write as _;
use std::io::{BufWriter, Read};
use std::path::Path;
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

/// Site root.
pub const BASE_URL: &str = "https://www.kap.org.tr";
/// `User-Agent` sent with every request.
pub const USER_AGENT: &str = concat!(
    "kap-cli/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/develooper1994/kap-cli)"
);
/// Appended to the message of errors that look like rate limiting or bot protection.
pub const WAF_HINT: &str = "The site may be limiting automated requests (WAF / bot protection). \
Stop for a while, raise --interval (e.g. 2), and do not run jobs in parallel.";

const RETRY_STATUSES: [u16; 4] = [429, 502, 503, 504];

/// A KAP request failed or returned an unusable response.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{message}")]
pub struct KapError {
    /// Human readable message (includes [`WAF_HINT`] when `blocked`).
    pub message: String,
    /// HTTP status, when the failure was an HTTP response.
    pub status: Option<u16>,
    /// Rate limited or refused by the site's protection (403/429, or HTML where JSON was expected).
    pub blocked: bool,
}

impl KapError {
    /// An error without status that is not a block.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            status: None,
            blocked: false,
        }
    }
}

/// Response language: path prefix `/tr/` or `/en/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    Tr,
    En,
}

impl Lang {
    /// `"tr"` or `"en"`.
    pub fn as_str(self) -> &'static str {
        match self {
            Lang::Tr => "tr",
            Lang::En => "en",
        }
    }
}

impl FromStr for Lang {
    type Err = KapError;
    fn from_str(s: &str) -> Result<Self, KapError> {
        match s {
            "tr" => Ok(Lang::Tr),
            "en" => Ok(Lang::En),
            _ => Err(KapError::new("lang must be 'tr' or 'en'")),
        }
    }
}

/// Quote one URL path segment (everything except `A-Za-z0-9_.-~` is percent-encoded as UTF-8).
pub fn segment(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'~') {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// A request handed to a [`Transport`].
#[derive(Debug, Clone, PartialEq)]
pub struct HttpRequest {
    /// Absolute URL.
    pub url: String,
    /// JSON body; when present the request is a POST with `Content-Type: application/json`.
    pub body: Option<Vec<u8>>,
    /// `Accept` header.
    pub accept: String,
    /// `Accept-Language` header.
    pub accept_language: String,
    /// `User-Agent` header.
    pub user_agent: String,
}

/// A response from a [`Transport`]. Statuses >= 400 are returned here, not as errors.
pub struct HttpResponse {
    pub status: u16,
    /// Lower-cased media type without parameters (e.g. `application/json`).
    pub content_type: String,
    /// Raw `Retry-After` header.
    pub retry_after: Option<String>,
    pub body: Box<dyn Read + Send>,
}

/// Network-level failure (DNS, connect, TLS, timeout, ...).
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{0}")]
pub struct TransportError(pub String);

/// Pluggable HTTP layer. The default is [`UreqTransport`]; tests use [`crate::mock::MockTransport`].
pub trait Transport: Send + Sync {
    /// Perform one request. Must follow redirects and keep cookies like a browser.
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError>;
}

/// Sleep function (injectable so tests can assert durations without waiting).
pub type Sleeper = Arc<dyn Fn(Duration) + Send + Sync>;

/// Blocking [`Transport`] on `ureq` with a persistent cookie jar.
pub struct UreqTransport {
    agent: ureq::Agent,
}

impl UreqTransport {
    /// `timeout` applies to connect and to each read and write separately (suits large
    /// streamed downloads).
    pub fn new(timeout: Duration) -> Self {
        // rustls with the ring provider (as with ureq 2), not ureq 3's default aws-lc-rs,
        // which builds C code (aws-lc-sys) on every wheel and release target. rustls marks
        // the ring provider deprecated only because it lacks post-quantum key exchange.
        #[allow(
            deprecated,
            reason = "ring lacks only post-quantum key exchange; see above"
        )]
        let provider = rustls::crypto::ring::default_provider();
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::Rustls)
            .unversioned_rustls_crypto_provider(Arc::new(provider))
            .build();
        let agent = ureq::Agent::config_builder()
            .tls_config(tls)
            .timeout_connect(Some(timeout))
            .timeout_per_read(Some(timeout))
            .timeout_per_write(Some(timeout))
            // statuses >= 400 are responses for KapClient's retry logic, not errors
            .http_status_as_error(false)
            .build()
            .new_agent(); // cookie jar is on through the "cookies" feature
        Self { agent }
    }
}

impl Transport for UreqTransport {
    fn send(&self, req: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let result = match &req.body {
            Some(body) => self
                .agent
                .post(&req.url)
                .header("Accept", &req.accept)
                .header("Accept-Language", &req.accept_language)
                .header("User-Agent", &req.user_agent)
                .header("Content-Type", "application/json")
                .send(&body[..]),
            None => self
                .agent
                .get(&req.url)
                .header("Accept", &req.accept)
                .header("Accept-Language", &req.accept_language)
                .header("User-Agent", &req.user_agent)
                .call(),
        };
        let resp = result.map_err(|e| TransportError(e.to_string()))?;
        let retry_after = resp
            .headers()
            .get("Retry-After")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let status = resp.status().as_u16();
        let body = resp.into_body();
        Ok(HttpResponse {
            status,
            // ureq 2 reported a missing Content-Type as text/plain
            content_type: body
                .mime_type()
                .unwrap_or("text/plain")
                .to_ascii_lowercase(),
            retry_after,
            body: Box::new(body.into_reader()),
        })
    }
}

/// Builder for [`KapClient`].
pub struct ClientBuilder {
    lang: Lang,
    base_url: String,
    min_interval: Duration,
    retries: u32,
    timeout: Duration,
    transport: Option<Arc<dyn Transport>>,
    sleeper: Option<Sleeper>,
}

impl ClientBuilder {
    /// Response language (default `tr`).
    pub fn lang(mut self, lang: Lang) -> Self {
        self.lang = lang;
        self
    }
    /// Site root (default [`BASE_URL`]); a trailing slash is dropped.
    pub fn base_url(mut self, url: impl Into<String>) -> Self {
        self.base_url = url.into().trim_end_matches('/').to_owned();
        self
    }
    /// Minimum time between request starts (default 500 ms).
    pub fn min_interval(mut self, d: Duration) -> Self {
        self.min_interval = d;
        self
    }
    /// Retries for network errors and 502-504 (default 3); 429 gets 2 more.
    pub fn retries(mut self, n: u32) -> Self {
        self.retries = n;
        self
    }
    /// Per-phase timeout of the default transport (default 60 s).
    pub fn timeout(mut self, d: Duration) -> Self {
        self.timeout = d;
        self
    }
    /// Replace the HTTP layer (fake transport for offline tests).
    pub fn transport(mut self, t: Arc<dyn Transport>) -> Self {
        self.transport = Some(t);
        self
    }
    /// Replace `thread::sleep` (fake sleeper for tests).
    pub fn sleeper(mut self, s: Sleeper) -> Self {
        self.sleeper = Some(s);
        self
    }
    /// Build the client.
    pub fn build(self) -> KapClient {
        KapClient {
            lang: self.lang,
            base_url: self.base_url,
            min_interval: self.min_interval,
            retries: self.retries,
            transport: self
                .transport
                .unwrap_or_else(|| Arc::new(UreqTransport::new(self.timeout))),
            sleeper: self.sleeper.unwrap_or_else(|| Arc::new(std::thread::sleep)),
            last: Mutex::new(None),
            requests: AtomicU64::new(0),
        }
    }
}

/// Small HTTP client for KAP.
///
/// `min_interval` keeps a pause between requests so bulk jobs stay polite. Transient
/// failures (network errors, HTTP 429 and 502-504) are retried with exponential backoff.
/// HTTP 500 is not retried because KAP also uses it for invalid input, such as a date
/// range over 91 days. Cookies are kept across requests.
pub struct KapClient {
    lang: Lang,
    base_url: String,
    min_interval: Duration,
    retries: u32,
    transport: Arc<dyn Transport>,
    sleeper: Sleeper,
    last: Mutex<Option<Instant>>,
    requests: AtomicU64,
}

impl KapClient {
    /// Builder with the defaults (tr, 500 ms interval, 3 retries, 60 s timeout).
    pub fn builder() -> ClientBuilder {
        ClientBuilder {
            lang: Lang::Tr,
            base_url: BASE_URL.to_owned(),
            min_interval: Duration::from_millis(500),
            retries: 3,
            timeout: Duration::from_secs(60),
            transport: None,
            sleeper: None,
        }
    }

    /// Client with defaults for `lang`.
    pub fn new(lang: Lang) -> Self {
        Self::builder().lang(lang).build()
    }

    /// Response language.
    pub fn lang(&self) -> Lang {
        self.lang
    }

    /// Site root without trailing slash.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Number of HTTP requests attempted so far (retries included).
    pub fn requests(&self) -> u64 {
        self.requests.load(Ordering::Relaxed)
    }

    /// Extra wait before a heavy request (e.g. a per-company archive).
    pub fn pause(&self, duration: Duration) {
        if !duration.is_zero() {
            (self.sleeper)(duration);
        }
    }

    /// `api/...` is under the language prefix; paths starting with `/` are site paths.
    pub fn url(&self, path: &str) -> String {
        if path.starts_with('/') {
            format!("{}{}", self.base_url, path)
        } else {
            format!("{}/{}/{}", self.base_url, self.lang.as_str(), path)
        }
    }

    fn pace(&self) {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(prev) = *last {
            let elapsed = prev.elapsed();
            if elapsed < self.min_interval {
                (self.sleeper)(self.min_interval.checked_sub(elapsed).unwrap());
            }
        }
        *last = Some(Instant::now());
    }

    /// Seconds to wait before retry `attempt` (1-based). 429 waits 10, 20, 40, 80, 160 s,
    /// honours `Retry-After` when larger, and is capped at 300 s; others wait 2^attempt s.
    fn backoff(status: u16, retry_after: Option<&str>, attempt: u32) -> Duration {
        if status != 429 {
            return Duration::from_secs(1u64 << attempt.min(30));
        }
        let mut wait = 10u64.saturating_mul(1u64 << (attempt - 1).min(30));
        if let Some(n) = retry_after.and_then(|v| v.trim().parse::<u64>().ok()) {
            wait = wait.max(n);
        }
        Duration::from_secs(wait.min(300))
    }

    fn open(
        &self,
        path: &str,
        payload: Option<&Value>,
        accept: &str,
    ) -> Result<HttpResponse, KapError> {
        let body = match payload {
            Some(v) => Some(
                serde_json::to_vec(v)
                    .map_err(|e| KapError::new(format!("Could not encode request body: {e}")))?,
            ),
            None => None,
        };
        let request = HttpRequest {
            url: self.url(path),
            body,
            accept: accept.to_owned(),
            accept_language: self.lang.as_str().to_owned(),
            user_agent: USER_AGENT.to_owned(),
        };
        let mut attempt = 0u32;
        loop {
            self.pace();
            self.requests.fetch_add(1, Ordering::Relaxed);
            match self.transport.send(&request) {
                Ok(resp) if resp.status < 400 => return Ok(resp),
                Ok(resp) => {
                    let code = resp.status;
                    let limit = self.retries + if code == 429 { 2 } else { 0 };
                    if RETRY_STATUSES.contains(&code) && attempt < limit {
                        attempt += 1;
                        (self.sleeper)(Self::backoff(code, resp.retry_after.as_deref(), attempt));
                        continue;
                    }
                    let blocked = code == 403 || code == 429;
                    let mut message = format!("KAP returned HTTP {code} for {path}.");
                    if blocked {
                        message = format!("{message} {WAF_HINT}");
                    }
                    return Err(KapError {
                        message,
                        status: Some(code),
                        blocked,
                    });
                }
                Err(error) => {
                    if attempt < self.retries {
                        attempt += 1;
                        (self.sleeper)(Duration::from_secs(1u64 << attempt.min(30)));
                        continue;
                    }
                    return Err(KapError::new(format!(
                        "Could not reach KAP for {path}: {error}"
                    )));
                }
            }
        }
    }

    /// Fetch `path` (POST when `body` is given) and return `(content_type, bytes)`.
    /// A typical `accept` is `"*/*"`.
    pub fn get_bytes(
        &self,
        path: &str,
        body: Option<&Value>,
        accept: &str,
    ) -> Result<(String, Vec<u8>), KapError> {
        let mut resp = self.open(path, body, accept)?;
        let mut buf = Vec::new();
        resp.body
            .read_to_end(&mut buf)
            .map_err(|e| KapError::new(format!("Could not read KAP response for {path}: {e}")))?;
        Ok((resp.content_type, buf))
    }

    /// Fetch and decode JSON. An HTML page instead of JSON is flagged `blocked`.
    pub fn get_json(&self, path: &str, body: Option<&Value>) -> Result<Value, KapError> {
        let (content_type, content) = self.get_bytes(path, body, "application/json")?;
        if content_type != "application/json" {
            if content_type == "text/html" {
                return Err(KapError {
                    message: format!(
                        "KAP returned an HTML page instead of JSON for {path}. {WAF_HINT}"
                    ),
                    status: None,
                    blocked: true,
                });
            }
            return Err(KapError::new(format!(
                "KAP returned {content_type} instead of JSON for {path}."
            )));
        }
        serde_json::from_slice(&content)
            .map_err(|_| KapError::new(format!("KAP returned invalid JSON for {path}.")))
    }

    /// Fetch a server-rendered page as text (invalid UTF-8 is replaced).
    pub fn get_text(&self, path: &str) -> Result<String, KapError> {
        let (_, content) = self.get_bytes(path, None, "text/html")?;
        Ok(String::from_utf8_lossy(&content).into_owned())
    }

    /// Stream a response to `destination` (created or truncated). Returns the byte count.
    pub fn download(
        &self,
        path: &str,
        destination: &Path,
        body: Option<&Value>,
    ) -> Result<u64, KapError> {
        let mut resp = self.open(path, body, "*/*")?;
        let io_err = |e: std::io::Error| {
            KapError::new(format!(
                "Could not save {path} to {}: {e}",
                destination.display()
            ))
        };
        let file = std::fs::File::create(destination).map_err(io_err)?;
        let mut out = BufWriter::with_capacity(1 << 20, file);
        let n = std::io::copy(&mut resp.body, &mut out).map_err(io_err)?;
        std::io::Write::flush(&mut out).map_err(io_err)?;
        Ok(n)
    }
}
