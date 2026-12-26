//! Use iOS's system resolver (including VPN and per-interface DNS), not resolv.conf.
// DNS-SD is a C API. Keep this exception confined to the audited platform wrapper;
// the rest of horizon-protocol retains its crate-level deny(unsafe_code).
#![allow(unsafe_code)]
use std::{
    ffi::{CString, c_char, c_void},
    time::{Duration, Instant},
};

type Service = *mut c_void;
type Callback = unsafe extern "C" fn(
    Service,
    u32,
    u32,
    i32,
    *const c_char,
    u16,
    u16,
    u16,
    *const c_void,
    u32,
    *mut c_void,
);

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

#[cfg_attr(target_os = "ios", link(name = "System"))]
unsafe extern "C" {
    fn DNSServiceQueryRecord(
        service: *mut Service,
        flags: u32,
        interface: u32,
        name: *const c_char,
        kind: u16,
        class: u16,
        callback: Callback,
        context: *mut c_void,
    ) -> i32;
    fn DNSServiceRefSockFD(service: Service) -> i32;
    fn DNSServiceProcessResult(service: Service) -> i32;
    fn DNSServiceRefDeallocate(service: Service);
}

unsafe extern "C" {
    // Darwin's nfds_t is unsigned int.
    fn poll(fds: *mut PollFd, count: u32, timeout: i32) -> i32;
}

struct Query(Service);
impl Drop for Query {
    fn drop(&mut self) {
        // SAFETY: this owns the successful query and callbacks run only synchronously below.
        unsafe { DNSServiceRefDeallocate(self.0) };
    }
}

#[derive(Default)]
struct Answer {
    done: bool,
    record: Option<(String, u16)>,
}

unsafe extern "C" fn answered(
    _service: Service,
    flags: u32,
    _interface: u32,
    error: i32,
    _name: *const c_char,
    kind: u16,
    class: u16,
    len: u16,
    data: *const c_void,
    _ttl: u32,
    context: *mut c_void,
) {
    // SAFETY: context points to Answer until the query is deallocated, on this thread.
    let answer = unsafe { &mut *context.cast::<Answer>() };
    if answer.done {
        return;
    }
    if error != 0 {
        log::debug!("Minecraft SRV: system DNS returned {error}");
        answer.done = true;
    } else if flags & 2 != 0 && kind == 33 && class == 1 && !data.is_null() {
        // SAFETY: DNS-SD supplies len initialized bytes valid for this callback.
        let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), len.into()) };
        answer.record = super::system_srv_record(bytes);
        answer.done = true;
    }
}

pub(super) fn query_srv(name: &str, timeout: Duration) -> Option<(String, u16)> {
    let name = CString::new(name).ok()?;
    let mut answer = Answer::default();
    let mut service = std::ptr::null_mut();
    // SAFETY: C strings and context outlive the query. No dispatch queue is installed;
    // callbacks execute only inside DNSServiceProcessResult on this thread.
    let error = unsafe {
        DNSServiceQueryRecord(
            &mut service,
            0,
            0,
            name.as_ptr(),
            33,
            1,
            answered,
            (&mut answer as *mut Answer).cast(),
        )
    };
    if error != 0 {
        log::debug!("Minecraft SRV: cannot start system DNS query: {error}");
        return None;
    }
    let query = Query(service);
    // SAFETY: query owns a live DNSServiceRef.
    let fd = unsafe { DNSServiceRefSockFD(query.0) };
    if fd < 0 {
        return None;
    }
    let deadline = Instant::now() + timeout;
    while !answer.done {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            log::debug!("Minecraft SRV: system DNS query timed out");
            break;
        }
        let mut event = PollFd {
            fd,
            events: 1,
            revents: 0,
        }; // POLLIN
        let millis = remaining.as_millis().clamp(1, i32::MAX as u128) as i32;
        // SAFETY: one valid pollfd; DNS-SD retains ownership of its descriptor.
        let ready = unsafe { poll(&mut event, 1, millis) };
        if ready < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
            continue;
        }
        if ready <= 0 || event.revents & 1 == 0 {
            break;
        }
        // SAFETY: poll reported readable; callbacks use the still-live answer above.
        if unsafe { DNSServiceProcessResult(query.0) } != 0 {
            break;
        }
    }
    drop(query);
    log::debug!("Minecraft SRV: {:?} => {:?}", name, answer.record);
    answer.record
}
