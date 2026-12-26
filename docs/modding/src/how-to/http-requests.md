# HTTP requests

A mod can make an HTTP or HTTPS request without blocking the game: `http_start` hands it
to the game's network threads and answers a handle at once, and the mod polls the handle
on later ticks until it is ready.

{{#include ../../../examples/src/http_request.rs:http}}

## What is checked

- The URL must be absolute with an `http` or `https` scheme and a host; other schemes,
  user-info (`user@host`) and relative URLs are refused.
- At most `MAX_HTTP_HEADERS` (32) headers, none with a line break.
- A `POST` body of at most `MAX_HTTP_BODY_BYTES` (4 MiB).
- `timeout_ms` 100 to 60000, and `max_bytes` 1 to `MAX_HTTP_BODY_BYTES`.
- At most 8 requests run at once; past that `http_start` answers `TooManyRequests` and
  the mod retries when one finishes.
- Redirects are followed up to five; a response larger than `max_bytes` fails with
  `TooLarge`, and a timeout with `Timeout`.

A finished request reports its status as the server sent it: a `404` is a `Ready`
response, not an error. `http_poll` answers `Ready` or `Failed` exactly once, then
`Unknown`; `http_cancel` withdraws a request whose answer nobody needs. The pool is
process-wide: a request started in one world keeps running if that world closes, and its
unpolled answer is dropped when the pending handles fill.
