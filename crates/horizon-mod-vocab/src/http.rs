//! Controlled HTTP(S) requests for mods: a request is handed to the game, runs off the
//! game's thread, and the mod polls for its answer.

/// The largest body a mod may send or receive, in bytes (4 MiB).
pub const MAX_HTTP_BODY_BYTES: usize = 4 * 1024 * 1024;
/// The largest number of request headers a mod may set.
pub const MAX_HTTP_HEADERS: usize = 32;

/// The HTTP methods a mod may use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, horizon_mod_api_macros::Wire)]
#[non_exhaustive]
pub enum HttpMethod {
    /// `GET`, no request body.
    Get,
    /// `POST` with the request's body.
    Post,
}

/// One request, checked when it starts: `timeout_ms` 100..=60000 and `max_bytes`
/// 1..=`MAX_HTTP_BODY_BYTES`.
#[derive(Clone, Debug, PartialEq, Eq, horizon_mod_api_macros::Wire)]
#[non_exhaustive]
pub struct HttpRequest {
    /// The absolute `http://` or `https://` URL.
    pub url: String,
    /// The method.
    pub method: HttpMethod,
    /// Request headers, at most `MAX_HTTP_HEADERS`; a name or value with a line
    /// break is refused.
    pub headers: Vec<(String, String)>,
    /// The `POST` body, at most `MAX_HTTP_BODY_BYTES`; ignored for `GET`.
    pub body: Vec<u8>,
    /// How long the whole request may take, in milliseconds.
    pub timeout_ms: u32,
    /// The most response bytes to keep, up to `MAX_HTTP_BODY_BYTES`.
    pub max_bytes: u32,
}

impl HttpRequest {
    /// A `GET` of `url`, 10 second timeout and 1 MiB response cap.
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            method: HttpMethod::Get,
            headers: Vec::new(),
            body: Vec::new(),
            timeout_ms: 10_000,
            max_bytes: 1024 * 1024,
        }
    }

    /// A `POST` of `url` with `body`, 10 second timeout and 1 MiB response cap.
    pub fn post(url: impl Into<String>, body: Vec<u8>) -> Self {
        Self {
            url: url.into(),
            method: HttpMethod::Post,
            headers: Vec::new(),
            body,
            timeout_ms: 10_000,
            max_bytes: 1024 * 1024,
        }
    }
}

/// A finished response: the status (3xx redirects are followed before it is
/// reported), the response headers and at most the request's `max_bytes` of body.
#[derive(Clone, Debug, PartialEq, Eq, horizon_mod_api_macros::Wire)]
pub struct HttpResponse {
    /// The status code.
    pub status: u16,
    /// Response headers, at most 64, names lowercased.
    pub headers: Vec<(String, String)>,
    /// The body, capped by the request's `max_bytes`.
    pub body: Vec<u8>,
}

/// Why a request failed before it produced a response.
#[derive(Clone, Debug, PartialEq, Eq, horizon_mod_api_macros::Wire)]
#[non_exhaustive]
pub enum HttpError {
    /// The URL is not absolute, or has no host.
    InvalidUrl,
    /// A scheme other than `http` or `https`.
    UnsupportedScheme,
    /// More than `MAX_HTTP_HEADERS`, a header with a line break, or `timeout_ms` or
    /// `max_bytes` out of range.
    InvalidRequest,
    /// More than five redirects.
    TooManyRedirects,
    /// The response was larger than the request's `max_bytes`.
    TooLarge,
    /// The request ran past its timeout.
    Timeout,
    /// The request could not be made (DNS, connect, TLS, connection reset).
    Network(String),
    /// Too many requests are running; retry when one finishes.
    TooManyRequests,
    /// The request was cancelled before it answered.
    Cancelled,
}

/// A started request's handle; it stays valid until it is polled to `Ready`/`Failed`
/// or cancelled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, horizon_mod_api_macros::Wire)]
pub struct HttpRequestId {
    /// The request's number, unique for the game's lifetime.
    pub id: u32,
}

/// What polling a request answers.
#[derive(Clone, Debug, PartialEq, Eq, horizon_mod_api_macros::Wire)]
#[non_exhaustive]
pub enum HttpState {
    /// Still running; ask again on a later tick.
    Pending,
    /// Finished with a response.
    Ready(HttpResponse),
    /// Finished without a response.
    Failed(HttpError),
    /// No such request: never started, already polled, or cancelled.
    Unknown,
}
