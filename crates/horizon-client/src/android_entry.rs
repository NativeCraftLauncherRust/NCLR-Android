//! Event-loop creation shared across platforms.
//!
//! On Android winit needs the `AndroidApp` handed to `android_main`; every other
//! platform just calls `EventLoop::new()`.

#[cfg(target_os = "android")]
mod imp {
    use std::sync::{Mutex, OnceLock};
    use winit::error::EventLoopError;
    use winit::event_loop::EventLoop;
    use winit::platform::android::activity::AndroidApp;
    use winit::platform::android::EventLoopBuilderExtAndroid;

    static ANDROID_APP: OnceLock<Mutex<Option<AndroidApp>>> = OnceLock::new();

    /// Remember the `AndroidApp` handed to `android_main` so later event loops use it.
    pub fn set_android_app(app: AndroidApp) {
        *ANDROID_APP
            .get_or_init(|| Mutex::new(None))
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(app);
    }

    /// The platform event loop. On Android it is bound to the stored `AndroidApp`.
    pub fn event_loop() -> Result<EventLoop<()>, EventLoopError> {
        let mut builder = EventLoop::builder();
        let app = ANDROID_APP
            .get()
            .and_then(|slot| slot.lock().unwrap_or_else(|e| e.into_inner()).clone());
        match app {
            Some(app) => builder.with_android_app(app).build(),
            None => builder.build(),
        }
    }
}

#[cfg(not(target_os = "android"))]
mod imp {
    use winit::error::EventLoopError;
    use winit::event_loop::EventLoop;

    /// The platform event loop.
    pub fn event_loop() -> Result<EventLoop<()>, EventLoopError> {
        EventLoop::new()
    }
}

pub use imp::event_loop;
#[cfg(target_os = "android")]
pub use imp::set_android_app;
