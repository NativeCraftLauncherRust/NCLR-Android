//! Android entry point for NCLR.
//!
//! `android_main` is the NativeActivity thread entry (winit's `android-activity`
//! backend). It binds the engine to the Android event loop and then runs the
//! same engine path the iOS shell uses (`horizon_ios_run`), which drives
//! `entry::prepare_ios` -> platform installs -> `entry::start`.
//!
//! The Android main thread stack is only ~1-2 MiB. A debug build of the engine
//! needs far more (the winit `resumed` -> `Renderer::new` path alone overflows
//! it), so the engine runs on a large mmap'd stack while staying on the same
//! OS thread (android-activity requires the looper to be polled from the main
//! thread).

#![cfg(target_os = "android")]

use std::ffi::CString;
use winit::platform::android::activity::AndroidApp;

fn init_logging() {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("NCLR"),
    );
}

/// Where the prepared `horizon-prepare` resource tree lives inside the app:
/// `<internal files>/horizon/resources`. The game's writable dir is
/// `<internal files>/horizon/game` (current directory while the engine runs).
pub fn resource_dirs(home: &std::path::Path) -> (std::path::PathBuf, std::path::PathBuf) {
    (
        home.join("horizon").join("resources"),
        home.join("horizon").join("game"),
    )
}

const STACK_GUARD_BYTES: usize = 64 * 1024;
/// Size of the stack the engine runs on.
const ENGINE_STACK_BYTES: usize = 128 * 1024 * 1024;

/// An anonymous mapping laid out as `[guard][stack][guard]`, so a stack
/// overflow hits a `PROT_NONE` page and faults cleanly instead of silently
/// running into unrelated memory.
struct MappedStack {
    base: *mut u8,
    len: usize,
    top: usize,
}

impl MappedStack {
    fn new() -> Option<Self> {
        unsafe {
            let len = STACK_GUARD_BYTES + ENGINE_STACK_BYTES + STACK_GUARD_BYTES;
            let base = libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_NONE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE,
                -1,
                0,
            );
            if base == libc::MAP_FAILED {
                return None;
            }
            let base = base as *mut u8;
            let body = base.add(STACK_GUARD_BYTES);
            if libc::mprotect(
                body as *mut libc::c_void,
                ENGINE_STACK_BYTES,
                libc::PROT_READ | libc::PROT_WRITE,
            ) != 0
            {
                libc::munmap(base as *mut libc::c_void, len);
                return None;
            }
            let top = body as usize + ENGINE_STACK_BYTES;
            Some(Self { base, len, top })
        }
    }
}

impl Drop for MappedStack {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.base as *mut libc::c_void, self.len);
        }
    }
}

#[cfg(target_arch = "aarch64")]
#[inline(never)]
unsafe fn call_on_stack(top: usize, arg: *mut u8, entry: extern "C" fn(*mut u8)) {
    // x19 is reserved by LLVM, so park the caller's stack pointer in x20.
    // `out("x20")` makes the compiler save/restore x20 around this block.
    unsafe {
        core::arch::asm!(
            "mov x20, sp",
            "mov sp, {top}",
            "blr {entry}",
            "mov sp, x20",
            top = in(reg) top,
            entry = in(reg) entry,
            inout("x0") arg => _,
            out("x20") _,
            out("lr") _,
            options(nostack),
        );
    }
}

struct StackRun<F: FnOnce() -> i32> {
    f: Option<F>,
    code: Option<i32>,
}

extern "C" fn stack_trampoline<F: FnOnce() -> i32>(arg: *mut u8) {
    let run = unsafe { &mut *(arg as *mut StackRun<F>) };
    if let Some(f) = run.f.take() {
        let code = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
            Ok(code) => code,
            Err(_) => {
                log::error!("NCLR: engine panicked on the engine stack");
                101
            }
        };
        run.code = Some(code);
    }
}

/// Runs `f` on a freshly mapped `ENGINE_STACK_BYTES` stack of the current
/// thread. Falls back to the caller's stack if the mapping cannot be created.
fn with_engine_stack<F: FnOnce() -> i32>(f: F) -> i32 {
    let mut f = Some(f);
    #[cfg(target_arch = "aarch64")]
    {
        if let Some(stack) = MappedStack::new() {
            log::info!(
                "NCLR: running the engine on a {} MiB stack",
                ENGINE_STACK_BYTES / (1024 * 1024)
            );
            let mut run = StackRun {
                f: f.take(),
                code: None,
            };
            unsafe {
                call_on_stack(
                    stack.top & !0xF,
                    &mut run as *mut StackRun<F> as *mut u8,
                    stack_trampoline::<F>,
                );
            }
            // `stack` is dropped here, after the engine stopped using it.
            return run.code.unwrap_or(1);
        }
        log::warn!("NCLR: could not map the engine stack; keeping the default thread stack");
    }
    match f.take() {
        Some(f) => f(),
        None => 1,
    }
}

#[unsafe(no_mangle)]
pub fn android_main(app: AndroidApp) {
    init_logging();
    log::info!("NCLR: android_main entered");
    horizon_client::android_entry::set_android_app(app.clone());

    let Some(home) = app.internal_data_path() else {
        log::error!("NCLR: Android supplied no application data directory");
        return;
    };
    let (resources, game_dir) = resource_dirs(&home);
    for dir in [&resources, &game_dir] {
        if let Err(error) = std::fs::create_dir_all(dir) {
            log::error!("NCLR: cannot create {}: {error}", dir.display());
            return;
        }
    }
    let resources_c = match CString::new(resources.to_string_lossy().as_bytes()) {
        Ok(value) => value,
        Err(_) => return,
    };
    let game_c = match CString::new(game_dir.to_string_lossy().as_bytes()) {
        Ok(value) => value,
        Err(_) => return,
    };
    let started = std::time::Instant::now();
    let code = with_engine_stack(move || {
        horizon_ios::horizon_ios_run(resources_c.as_ptr(), game_c.as_ptr())
    });
    log::info!(
        "NCLR: engine returned {code} after {} ms",
        started.elapsed().as_millis()
    );
    std::process::exit(if code == 0 { 0 } else { 1 });
}