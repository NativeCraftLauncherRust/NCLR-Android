//! A controlled HTTP request: start it, poll it on later ticks (issue #27).
// ANCHOR: http
use mod_api::{ClientHost, HttpRequest, HttpRequestId, HttpState};

/// Starts a GET of `url` with a five second timeout; the game answers it on a later
/// tick, so the calling hook does not block.
pub fn start(host: &mut dyn ClientHost, url: &str) -> Option<HttpRequestId> {
    let mut request = HttpRequest::get(url);
    request.timeout_ms = 5_000;
    host.http_start(&request).ok()
}

/// Polls a request once: `Pending` until it finishes, then `Ready` or `Failed`.
pub fn poll(host: &mut dyn ClientHost, id: HttpRequestId) -> HttpState {
    host.http_poll(id)
}
// ANCHOR_END
