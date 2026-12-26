//! Host method declarations; access defaults and game forwarders are generated.
#![allow(unused_variables)]
use crate::*;
/// The server host's methods of the `http` area, implemented by the game and reached through [`ServerHost`].
#[horizon_mod_api_macros::host_area]
pub trait HttpServerHost {
    /// Side: server.
    /// Starts an HTTP GET of `url` and returns at once: the answer comes later, to this mod only, through
    /// `Hooks::http_response` with the returned ticket and `token`, on the server thread at the start of a
    /// later tick. The tick never waits for the network. Redirects are not followed, and no header but the
    /// engine's own is sent.
    ///
    /// Nothing is allowed by default. The call needs both `[native] http = true` in the native package the game
    /// loaded for the calling mod (another mod's declaration does not count; native mods only), and the server
    /// admin's `[mod_http.<mod id>] hosts` or `local_hosts` in `server.toml` naming the URL's host and port. A name
    /// in `hosts` reaches public addresses only; a local service needs its literal address in `hosts`, or its name in
    /// `local_hosts`, and is otherwise a `Connection` failure with nothing sent. The admin's `max_body_kib` (default
    /// 1024, at most 8192) bounds the body. `timeout_seconds` (default 10, at most 30) is one deadline for the whole
    /// request, resolving, connecting, TLS and the body: the request is over by then, as a `Timeout` failure at
    /// worst. The deadline is the request's, not the hook's: the answer is handed over at a later tick, so
    /// `http_response` can run after it, when a pause or the tick budget holds the answer for a later tick.
    ///
    /// Refused with `NotInMod` outside a mod's hook, `NotPermitted` without the package's declaration (also on a
    /// client and for an unidentified caller), `InvalidUrl` for anything but an absolute `http` or `https` URL
    /// without a user name or password, `HostNotAllowed` for a host or port the admin did not list, and `TooMany`
    /// with `MAX_PENDING_HTTP` requests of the mod still waiting or the server's requests all in flight. Only a
    /// request that was started is answered, never in the tick it was made; the answer is dropped with the world.
    #[access(WorldOnly)]
    fn http_get(&mut self, url: &str, token: u64) -> Result<HttpTicket, HttpRefusal>;
}

/// The host's HTTP methods, implemented by the game and reached through [`crate::Host`].
#[horizon_mod_api_macros::host_area]
pub trait HttpHost {
    /// Side: both.
    /// Starts a request on the game's network threads and answers its handle at once:
    /// nothing blocks the calling hook. Poll [`http_poll`](Self::http_poll) on a later tick
    /// until it answers `Ready` or `Failed`, then the handle is spent. At most 8 requests
    /// run at once (`TooManyRequests`); an http(s) scheme, at most `MAX_HTTP_HEADERS`
    /// headers, a body of at most `MAX_HTTP_BODY_BYTES`, a timeout of 100..=60000 ms and a
    /// response cap of 1..=`MAX_HTTP_BODY_BYTES` are enforced. Redirects are followed up
    /// to five. The response's status is reported as it came (a 4xx is not an error).
    #[access(WorldOnly)]
    fn http_start(&mut self, request: &HttpRequest) -> Result<HttpRequestId, HttpError>;
    /// Side: both.
    /// Polls a request: `Pending` while it runs, then `Ready` or `Failed` once and
    /// `Unknown` after that. A handle from an earlier connection is `Unknown` too.
    #[access(WorldOnly)]
    fn http_poll(&mut self, id: HttpRequestId) -> HttpState;
    /// Side: both.
    /// Withdraws a request: true when it was still running or waiting to be polled. Its
    /// answer, if one arrives, is dropped.
    #[access(WorldOnly)]
    fn http_cancel(&mut self, id: HttpRequestId) -> bool;
}
