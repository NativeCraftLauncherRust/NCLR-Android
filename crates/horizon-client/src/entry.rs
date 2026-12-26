//! Startup shared by the gameplay library and its executable.
use crate::{crash, game, logging};
use horizon_mod_package::selection::{Argument, LaunchArguments};
use std::path::PathBuf;
#[cfg(target_os = "ios")]
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
pub(crate) mod dedicated_arguments;
pub(crate) mod runtime_environment;

// UIKit owns the launcher, winit owns the only game event loop. A request
// becomes visible to UIKit only after the event handler has finished parking.
#[cfg(any(target_os = "ios", test))]
pub mod ios_launcher {
    use std::sync::atomic::{AtomicU8, Ordering};

    /// UIKit implementations are supplied by the iOS shell. The client
    /// validates ownership and frame bounds before calling these safe hooks.
    #[cfg(target_os = "ios")]
    pub struct NativeUi {
        pub glass_frame: fn(&str) -> bool,
        pub mod_panel: fn(&str, &str) -> i32,
    }

    #[cfg(target_os = "ios")]
    pub static NATIVE_UI: std::sync::OnceLock<NativeUi> = std::sync::OnceLock::new();

    const PLAYING: u8 = 0;
    const RETURNING: u8 = 1;
    const PARKED: u8 = 2;
    const RESUMING: u8 = 3;
    // Engine-only shells do not have a launcher window to restore.
    const DETACHED: u8 = 4;
    static STATE: AtomicU8 = AtomicU8::new(DETACHED);

    pub fn attach() {
        transition(DETACHED, PLAYING);
    }

    pub(crate) fn attached() -> bool {
        STATE.load(Ordering::Acquire) != DETACHED
    }

    pub(crate) fn sleeping() -> bool {
        matches!(STATE.load(Ordering::Acquire), PARKED | RESUMING)
    }

    fn transition(from: u8, to: u8) -> bool {
        STATE
            .compare_exchange(from, to, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    pub(crate) fn request_return() {
        transition(PLAYING, RETURNING);
    }

    pub(crate) fn returning() -> bool {
        STATE.load(Ordering::Acquire) == RETURNING
    }

    pub fn parked() -> bool {
        STATE.load(Ordering::Acquire) == PARKED
    }

    pub fn resume() -> bool {
        transition(PARKED, RESUMING)
    }

    pub(crate) fn playing() -> bool {
        matches!(STATE.load(Ordering::Acquire), DETACHED | PLAYING)
    }

    pub(crate) trait Host {
        fn park(&mut self) -> bool;
        fn wake(&mut self) -> bool;
    }

    // Called only by the active event loop, outside input callbacks. Never
    // retain a failed request that could fire later in a different world.
    pub(crate) fn wait_in_launcher(host: &mut impl Host) -> bool {
        match STATE.load(Ordering::Acquire) {
            RETURNING => {
                if host.park() {
                    transition(RETURNING, PARKED);
                    true
                } else {
                    transition(RETURNING, PLAYING);
                    false
                }
            }
            PARKED => true,
            RESUMING => {
                if !host.wake() {
                    transition(RESUMING, PARKED);
                    return true;
                }
                transition(RESUMING, PLAYING);
                false
            }
            _ => false,
        }
    }

    #[test]
    fn repeated_returns_are_acknowledged_once_and_never_replayed() {
        #[derive(Default)]
        struct Title {
            ready: bool,
            parks: usize,
            wakes: usize,
        }
        impl Host for Title {
            fn park(&mut self) -> bool {
                assert!(!parked() && !resume());
                self.parks += 1;
                self.ready
            }
            fn wake(&mut self) -> bool {
                assert!(!playing());
                self.wakes += 1;
                self.ready
            }
        }
        assert!(!attached() && playing());
        request_return();
        assert!(!parked() && !resume());
        attach();
        let mut title = Title::default();
        for cycle in 1..=100 {
            title.ready = false;
            request_return();
            assert!(!wait_in_launcher(&mut title));
            assert!(playing() && !resume());
            title.ready = true;
            assert!(!wait_in_launcher(&mut title));
            request_return();
            request_return();
            assert!(wait_in_launcher(&mut title));
            request_return();
            attach();
            assert!(parked() && sleeping() && wait_in_launcher(&mut title));
            assert!(resume() && !resume());
            assert!(!wait_in_launcher(&mut title));
            assert_eq!((title.parks, title.wakes), (2 * cycle, cycle));
            assert!(playing());
        }
        request_return();
        assert!(wait_in_launcher(&mut title));
        title.ready = false;
        assert!(resume() && wait_in_launcher(&mut title));
        assert!(parked() && !playing());
        title.ready = true;
        assert!(resume() && !wait_in_launcher(&mut title));
        assert!(playing());
    }
}

/// Validated startup state. No native hooks or workers may run before prepare returns.
pub struct Startup {
    launch: LaunchArguments,
    options: game::Options,
    _capture: Option<horizon_mod_package::output::Capture>,
}

impl Startup {
    /// Validated launch context used by the platform's code loader.
    pub fn launch(&self) -> &LaunchArguments {
        &self.launch
    }
}

/// Holder mode runs first. The game's sole Options validation reads arguments/environment
/// and resource marker metadata only: no logging, account loading, mods or worker threads.
/// Account IO, cwd changes and command registration remain in Options::read, after leases.
pub fn prepare() -> Startup {
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    horizon_mod_package::holder::enter();
    game::exit_if_supervisor_is_gone();
    let result: crate::Result<_> = (|| {
        let mut command = std::process::Command::new(std::env::current_exe()?);
        command.args(std::env::args_os().skip(1));
        let launch = LaunchArguments::for_command(&command)?;
        let options = game::Options::validate(launch.clone())?;
        Ok((launch, options))
    })();
    let (launch, options) = result.unwrap_or_else(|error| {
        eprintln!("Horizon: {error}");
        std::process::exit(game::exit_code::USAGE);
    });
    let Some(options) = options else {
        std::process::exit(0);
    };
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    let capture = horizon_mod_package::holder::acquire(&launch);
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    let capture = None;
    Startup {
        launch,
        options,
        _capture: capture,
    }
}

#[cfg(target_os = "ios")]
static IOS_MOTION: std::sync::Mutex<[f64; 2]> = std::sync::Mutex::new([0.0; 2]);

#[cfg(target_os = "ios")]
static IOS_HARDWARE_ATTACHED: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "ios")]
static IOS_KEYBOARD_MOUSE_ACTIVE: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "ios")]
static IOS_HARDWARE_MOUSE: AtomicBool = AtomicBool::new(false);
#[cfg(target_os = "ios")]
static IOS_HARDWARE_KEYBOARD: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "ios")]
static IOS_TOUCHES_IDLE: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "ios")]
static IOS_GAME_FOREGROUND: AtomicBool = AtomicBool::new(true);

#[cfg(target_os = "ios")]
pub fn set_ios_game_foreground(active: bool) {
    IOS_GAME_FOREGROUND.store(active, Ordering::Relaxed);
}

pub(crate) fn ios_game_foreground() -> bool {
    #[cfg(target_os = "ios")]
    return IOS_GAME_FOREGROUND.load(Ordering::Relaxed);
    #[cfg(not(target_os = "ios"))]
    false
}

#[cfg(target_os = "ios")]
pub fn set_ios_touches_idle(idle: bool) {
    IOS_TOUCHES_IDLE.store(idle, Ordering::Relaxed);
}

#[cfg(target_os = "ios")]
pub(crate) fn ios_touches_idle() -> bool {
    IOS_TOUCHES_IDLE.load(Ordering::Relaxed)
}

#[cfg(target_os = "ios")]
static IOS_GAMEPAD: std::sync::LazyLock<std::sync::Mutex<crate::gamepad::ios::Input>> =
    std::sync::LazyLock::new(Default::default);

#[cfg(target_os = "ios")]
pub fn set_ios_gamepad_device(family: i32) {
    use crate::gamepad::GlyphStyle;
    let style = match family {
        1 => Some(GlyphStyle::Xbox),
        2 => Some(GlyphStyle::PlayStation),
        3 => Some(GlyphStyle::Nintendo),
        4 => Some(GlyphStyle::DualShock4),
        5 => Some(GlyphStyle::DualShock3),
        6 => Some(GlyphStyle::Steam),
        7 => Some(GlyphStyle::Generic),
        _ => None,
    };
    if let Ok(mut pad) = IOS_GAMEPAD.lock() {
        pad.set_device(style);
    }
}

#[cfg(target_os = "ios")]
pub fn set_ios_gamepad_state(buttons: u32, left: [f32; 2], right: [f32; 2], triggers: [f32; 2]) {
    if let Ok(mut pad) = IOS_GAMEPAD.lock() {
        pad.update(crate::gamepad::ios::decode(buttons, left, right, triggers));
    }
}

#[cfg(target_os = "ios")]
pub(crate) fn take_ios_gamepad_sample() -> crate::gamepad::ios::Sample {
    IOS_GAMEPAD.lock().map(|mut pad| pad.take()).unwrap_or_default()
}

#[cfg(target_os = "ios")]
pub fn add_ios_motion(x: f64, y: f64) {
    if !x.is_finite() || !y.is_finite() {
        return;
    }
    if let Ok(mut motion) = IOS_MOTION.lock() {
        motion[0] = (motion[0] + x).clamp(-180.0, 180.0);
        motion[1] = (motion[1] + y).clamp(-180.0, 180.0);
    }
}

#[cfg(target_os = "ios")]
pub(crate) fn take_ios_motion() -> [f64; 2] {
    IOS_MOTION.lock().map_or([0.0; 2], |mut motion| std::mem::take(&mut *motion))
}

#[cfg(target_os = "ios")]
pub fn set_ios_hardware_input(attached: bool, mouse: bool) {
    IOS_HARDWARE_ATTACHED.store(attached, Ordering::SeqCst);
    IOS_HARDWARE_MOUSE.store(attached && mouse, Ordering::SeqCst);
    if !attached {
        note_ios_touch_input();
    }
}

/// Horizon PE: the device shows no pointer of its own (a phone), so a
/// GameController mouse's motion is the pointer the game has to draw in the
/// screens that take one. A pad's system pointer is already there.
#[cfg(target_os = "ios")]
static IOS_HARDWARE_POINTER_OWN: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "ios")]
pub fn set_ios_hardware_pointer_own(own: bool) {
    IOS_HARDWARE_POINTER_OWN.store(own, Ordering::SeqCst);
}

#[cfg(target_os = "ios")]
pub fn ios_hardware_pointer_own() -> bool {
    IOS_HARDWARE_POINTER_OWN.load(Ordering::SeqCst)
}

/// Called by the shell for real GameController events. Connection and
/// cursor initialization are handled separately from gameplay input.
#[cfg(target_os = "ios")]
pub fn note_ios_keyboard_mouse_input() {
    if IOS_HARDWARE_ATTACHED.load(Ordering::SeqCst) {
        IOS_KEYBOARD_MOUSE_ACTIVE.store(true, Ordering::SeqCst);
    }
}

#[cfg(target_os = "ios")]
pub(crate) fn note_ios_touch_input() {
    IOS_KEYBOARD_MOUSE_ACTIVE.store(false, Ordering::SeqCst);
}

#[cfg(target_os = "ios")]
pub(crate) fn ios_keyboard_mouse_active() -> bool {
    IOS_HARDWARE_ATTACHED.load(Ordering::SeqCst)
        && IOS_KEYBOARD_MOUSE_ACTIVE.load(Ordering::SeqCst)
}

#[cfg(target_os = "ios")]
pub(crate) fn ios_hardware_mouse() -> bool {
    IOS_HARDWARE_MOUSE.load(Ordering::SeqCst)
}

/// Whether a hardware keyboard is attached. The shell reports it separately
/// from `attached` (which also covers a mouse alone): a key from GameController
/// only means the player is on the keyboard when one is really there, and a
/// mouse alone must not turn synthetic IME keys into the keyboard/mouse mode.
#[cfg(target_os = "ios")]
pub fn set_ios_keyboard_connected(attached: bool) {
    IOS_HARDWARE_KEYBOARD.store(attached, Ordering::SeqCst);
}

/// The same fact under the name the first shell bridge used; both are kept so
/// either FFI spelling reaches the flag.
#[cfg(target_os = "ios")]
pub fn set_ios_hardware_keyboard(attached: bool) {
    set_ios_keyboard_connected(attached);
}

#[cfg(target_os = "ios")]
pub(crate) fn ios_hardware_keyboard() -> bool {
    IOS_HARDWARE_KEYBOARD.load(Ordering::SeqCst)
}

/// Other targets have no shell to report a keyboard: a real key event is the
/// keyboard (Horizon PE classifies them the same way).
#[cfg(not(target_os = "ios"))]
pub(crate) fn ios_hardware_keyboard() -> bool {
    true
}

/// Other targets have no shell telling them a hardware mouse is attached, and
/// the code that asks is shared: the game draws its own pointer there.
#[cfg(not(target_os = "ios"))]
pub(crate) fn ios_hardware_mouse() -> bool {
    false
}

#[cfg(target_os = "ios")]
static IOS_RUMBLE: AtomicU64 = AtomicU64::new(0);

/// A pad pulse for the shell: intensity (0..65535) in the low 16 bits, the
/// milliseconds in the next 16. The latest one wins; the shell polls it and
/// plays it through the controller's own Core Haptics engine.
#[cfg(target_os = "ios")]
pub fn push_ios_rumble(intensity: u16, millis: u16) {
    IOS_RUMBLE.store(u64::from(intensity) | (u64::from(millis) << 16), Ordering::SeqCst);
}

#[cfg(target_os = "ios")]
pub fn take_ios_rumble() -> u64 {
    IOS_RUMBLE.swap(0, Ordering::SeqCst)
}

#[cfg(target_os = "ios")]
static IOS_TOUCH_HAPTIC: AtomicU8 = AtomicU8::new(0);

/// A finger pressed a control on the touch screen: Horizon PE answers with a
/// UIKit haptic tick, which is the phone's own feedback. The latest style wins
/// (`0` light, `1` medium, `2` selection) and the shell plays it.
#[cfg(target_os = "ios")]
pub fn push_ios_touch_haptic(style: u8) {
    IOS_TOUCH_HAPTIC.store(style, Ordering::SeqCst);
}

#[cfg(target_os = "ios")]
pub fn take_ios_touch_haptic() -> u8 {
    IOS_TOUCH_HAPTIC.swap(0, Ordering::SeqCst)
}

/// Off iOS there is no phone to tick: the touch controls have no haptics.
#[cfg(not(target_os = "ios"))]
pub fn push_ios_touch_haptic(_style: u8) {}

#[cfg(not(target_os = "ios"))]
pub fn take_ios_touch_haptic() -> u8 {
    0
}

#[cfg(target_os = "ios")]
static IOS_POINTER_HIDDEN: AtomicBool = AtomicBool::new(false);

/// Whether the game currently holds the pointer (playing) and the shell
/// should hide the system cursor. Menus release it so their cursor returns.
#[cfg(target_os = "ios")]
pub fn set_ios_pointer_hidden(hidden: bool) {
    IOS_POINTER_HIDDEN.store(hidden, Ordering::SeqCst);
}

#[cfg(target_os = "ios")]
pub fn ios_pointer_hidden() -> bool {
    IOS_POINTER_HIDDEN.load(Ordering::SeqCst)
}

#[cfg(target_os = "ios")]
static IOS_TOUCH_OPTIONS: std::sync::Mutex<std::collections::VecDeque<(u16, f32)>> =
    std::sync::Mutex::new(std::collections::VecDeque::new());

/// Keep the latest slider value per option between reload barriers. A reload
/// stays ordered with both the values before it and the values after it.
#[cfg(target_os = "ios")]
pub fn push_ios_touch_option(option: u16, value: f32) {
    if !value.is_finite() { return; }
    let mut pending = IOS_TOUCH_OPTIONS.lock().unwrap_or_else(|error| error.into_inner());
    if option != 12 {
        if let Some(existing) = pending.iter_mut().rev().take_while(|(kind, _)| *kind != 12)
            .find(|(kind, _)| *kind == option)
        {
            existing.1 = value;
            return;
        }
    }
    pending.push_back((option, value));
}

#[cfg(target_os = "ios")]
pub fn take_ios_touch_option() -> Option<(u16, f32)> {
    IOS_TOUCH_OPTIONS.lock().unwrap_or_else(|error| error.into_inner()).pop_front()
}

#[cfg(target_os = "ios")]
static IOS_MENU_OPEN: AtomicBool = AtomicBool::new(false);

/// Whether a screen owns the fingers right now: the title, a menu, a dialog or
/// the sign editor. The shell's virtual mouse only sends a right click in that
/// state, because in the world the same hold already digs or uses.
#[cfg(target_os = "ios")]
pub fn set_ios_menu_open(open: bool) {
    IOS_MENU_OPEN.store(open, Ordering::SeqCst);
}

#[cfg(target_os = "ios")]
pub fn ios_menu_open() -> bool {
    IOS_MENU_OPEN.load(Ordering::SeqCst)
}

// Single atomic snapshot for the UIKit launch overlay. 0 is pre-loader,
// 1..=10 are STAGE_LINES, 11 releases the overlay until the next launch.
#[cfg(target_os = "ios")]
static IOS_BOOT_STAGE: AtomicU32 = AtomicU32::new(0);

#[cfg(target_os = "ios")]
pub fn ios_boot_stage(reset: bool) -> u32 {
    if reset {
        IOS_BOOT_STAGE.store(0, Ordering::Relaxed);
    }
    IOS_BOOT_STAGE.load(Ordering::Relaxed)
}

#[cfg(target_os = "ios")]
pub(crate) fn ios_report_boot_stage(stage: u32) {
    IOS_BOOT_STAGE.fetch_max(stage.min(11), Ordering::Relaxed);
}

#[cfg(target_os = "ios")]
static IOS_LOCKED_MOUSE_CURSOR: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "ios")]
pub fn set_ios_locked_mouse_cursor(locked: bool) {
    IOS_LOCKED_MOUSE_CURSOR.store(locked, Ordering::SeqCst);
}

#[cfg(target_os = "ios")]
pub fn ios_locked_mouse_cursor() -> bool {
    IOS_LOCKED_MOUSE_CURSOR.load(Ordering::SeqCst)
}

/// The shell's virtual-mouse drag is active: one finger is turning the view,
/// so the touch layer must leave that finger's look to the drag instead of
/// turning the camera a second time.
#[cfg(target_os = "ios")]
static IOS_VIRTUAL_MOUSE: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "ios")]
pub fn set_ios_virtual_mouse(active: bool) {
    IOS_VIRTUAL_MOUSE.store(active, Ordering::SeqCst);
}

#[cfg(target_os = "ios")]
pub fn ios_virtual_mouse() -> bool {
    IOS_VIRTUAL_MOUSE.load(Ordering::SeqCst)
}

#[cfg(not(target_os = "ios"))]
pub fn ios_virtual_mouse() -> bool {
    false
}

/// The shell's menu virtual-mouse mode: a relative pointer the engine owns,
/// apart from the drag flag above. Gameplay keeps native touch.
#[cfg(target_os = "ios")]
static IOS_VIRTUAL_MOUSE_MODE: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "ios")]
pub fn set_ios_virtual_mouse_mode(enabled: bool) {
    IOS_VIRTUAL_MOUSE_MODE.store(enabled, Ordering::SeqCst);
}

/// Read by the menu-pointer consumer that selects the engine-owned pointer;
/// that consumer is not in this tree yet.
#[cfg(target_os = "ios")]
#[allow(dead_code)]
pub fn ios_virtual_mouse_mode() -> bool {
    IOS_VIRTUAL_MOUSE_MODE.load(Ordering::SeqCst)
}

// Startup jobs finish on different threads. Each bit records one completed
// menu prerequisite, so parallel work and retries cannot double-count.
#[cfg(target_os = "ios")]
static IOS_MENU_TASKS: AtomicU32 = AtomicU32::new(0);

#[cfg(target_os = "ios")]
pub fn ios_menu_tasks(reset: bool) -> u32 {
    if reset {
        IOS_MENU_TASKS.store(0, Ordering::Relaxed);
    }
    IOS_MENU_TASKS.load(Ordering::Relaxed)
}

#[cfg(target_os = "ios")]
pub(crate) fn ios_menu_task(index: u32) {
    IOS_MENU_TASKS.fetch_or(1 << index, Ordering::Relaxed);
}

/// iOS startup: the app has no command line, so the shell supplies the resource
/// directory and the writable game directory. The synthetic command line is
/// accepted by the same parser the desktop executable uses.
pub fn prepare_ios(resources: PathBuf, game_dir: PathBuf) -> Result<Startup, String> {
    #[cfg(target_os = "ios")]
    horizon_threads::ios_memory::start();
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut command = std::process::Command::new(exe);
    command
        .arg("--resources")
        .arg(resources)
        .arg("--game-dir")
        .arg(game_dir)
        .arg("--no-pause");
    let launch =
        LaunchArguments::for_command(&command).map_err(|error| error.to_string())?;
    let options = game::Options::validate(launch.clone())
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "iOS startup cannot use --help".to_owned())?;
    #[cfg(target_os = "ios")]
    crate::entry::ios_menu_task(0);
    Ok(Startup {
        launch,
        options,
        _capture: None,
    })
}

/// Refuse startup if any merged copy could not be installed, before loading any mod.
/// Cells cannot roll back: each copy merges all requesting rows, so stopping the whole
/// start is how we ensure none of a refused mod's rows run.
pub fn installed(patched: &[(&str, &[&str], bool)]) {
    let refusals = installation_refusals(patched);
    for line in &refusals {
        eprintln!("{line}");
    }
    if !refusals.is_empty() {
        std::process::exit(game::exit_code::ERROR);
    }
}

fn installation_refusals(patched: &[(&str, &[&str], bool)]) -> Vec<String> {
    patched.iter().filter(|(_, _, installed)| !installed).map(|(target, mods, _)| {
        format!("Horizon: {}: {target}: a patched copy was already installed; the game was not started", mods.join(", "))
    }).collect()
}

/// Code-runtime services supplied by the platform at startup.
pub struct CodeRuntime {
    pub initialize: fn(&[mod_api::PackageInfo]),
    pub refusal: fn(&str) -> Option<String>,
    pub startup_refused: fn(&str) -> bool,
}
static CODE_RUNTIME: std::sync::OnceLock<CodeRuntime> = std::sync::OnceLock::new();
pub(crate) fn initialize_code(inventory: &[mod_api::PackageInfo]) {
    let runtime = CODE_RUNTIME
        .get()
        .expect("code initialization requires entry::start");
    (runtime.initialize)(inventory);
}
pub(crate) fn code_startup_refused(id: &str) -> bool {
    CODE_RUNTIME
        .get()
        .is_some_and(|runtime| (runtime.startup_refused)(id))
}
pub(crate) fn code_refusal(id: &str) -> Option<String> {
    CODE_RUNTIME.get().and_then(|runtime| (runtime.refusal)(id))
}

/// Start the engine with dependency-ordered code supplied by the host.
pub fn start<G>(
    native: horizon_mod_package::runtime::Runtime,
    load: impl FnOnce(
        &horizon_mod_package::runtime::Runtime,
        &LaunchArguments,
    ) -> (horizon_mod_package::selection::StartupPackages, G),
    code: CodeRuntime,
    startup: Startup,
) {
    // The startup spans count from here, before the allocator, hooks and languages are set up.
    let started = std::time::Instant::now();
    let _ = CODE_RUNTIME.set(code);
    let Startup {
        launch,
        options,
        _capture,
    } = startup;
    runtime_environment::capture(&launch);
    horizon_threads::configure_allocator();
    // The controller glyphs' provider: Horizon's own, until a platform crate registers its own.
    horizon_client::pad_glyph::install();
    // Splitscreen's app, until its crate registers it (spec #14206).
    game::split::register();
    // horizon-extras (docs/forking.md): without the feature, no Horizon Settings or Mods page.
    if !cfg!(feature = "horizon-extras") {
        horizon_client::options_ui::HORIZON_EXTRAS
            .store(false, std::sync::atomic::Ordering::Relaxed);
    }
    horizon_client::telemetry::mark_start();
    // Opt-in telemetry keeps each crash report (docs/telemetry.md), whatever the mode.
    crash::on_report(horizon_client::telemetry::keep_crash);
    // Crates above the engine registered their hooks before this (horizon-official's `main`),
    // then the Horizon parts still in this crate; none registers after this point.
    game::player_hooks::register();
    // `horizon-controller.txt` (platform, still in this crate's input until the controllers move
    // out, layer plan M6), one player's side per seat.
    if let Err(e) = horizon_hooks::settings::register(&horizon_client::gamepad::store::STORE) {
        log::error!("Controllers: their settings came too late: {e}");
    }
    horizon_hooks::engine::seal();
    // The text crates ship (`horizon_hooks::lang`), loaded with the game's own languages.
    horizon_client::lang::install_crate_files(horizon_hooks::lang::engine::all());
    horizon_client::spans::startup::init(started);
    logging::set_game_home(launch.context.home.clone());
    let is_convert = launch
        .rest
        .iter()
        .any(|arg| matches!(arg, Argument::Convert(_)));
    // The dedicated server logs in its own folder, as vanilla's does; the game in its home.
    let (home, side, thread) = if launch
        .rest
        .iter()
        .any(|arg| matches!(arg, Argument::Dedicated(_)))
    {
        (launch.context.game_dir.clone(), "server", "Server thread")
    } else if is_convert {
        (launch.context.home.clone(), "server", "Convert thread")
    } else {
        // A player's own log stays separate; crash reports follow the shared home.
        if let Some(dir) = launch.rest.iter().find_map(|arg| match arg {
            Argument::Value(name, value) if name == "--player-dir" => Some(value),
            _ => None,
        }) {
            logging::set_player_dir(std::path::absolute(dir).unwrap_or_else(|_| dir.into()));
        }
        (launch.context.home.clone(), "client", "Render thread")
    };
    if !is_convert {
        logging::init(
            logging::player_dir_override().unwrap_or(home.as_path()),
            thread,
        );
    }
    // The log's first line names the build, so a bug report that carries the log says which one it was.
    log::info!("Horizon {}", crash::version());
    log::info!("Horizon: startup: entry::start; mods load next");
    // The machine's power state, on its own thread at 1 Hz and never in the frame loop: the
    // window's tick says in the log what changed, and the graphics page says what the OS is
    // reporting about the machine (its energy saver, or a CPU held below full speed;
    // `horizon_system::power`, docs/graphics.md). A dedicated server has no window and no page,
    // so it doesn't start the thread.
    if side == "client" {
        horizon_system::power::start();
    }
    // Mods' startup bars and lines (`RegistrationContext::progress`), before they register.
    game::startup_progress::install(side == "server");
    // Mod loading emits refusals; both client and dedicated logs must exist first.
    let (packages, _loaded_code) = load(&native, &launch);
    #[cfg(target_os = "ios")]
    crate::entry::ios_menu_task(1);
    log::info!("Horizon: startup: mods and wasm inventory loaded");
    if !is_convert {
        crash::install(home.clone(), side);
    }
    if horizon_world::native_load_hooks::install(
        horizon_world::native_load_hooks::NativeLoadHooks {
            item_ability_default: horizon_items::item_abilities::vanilla_can_perform,
            loot_ability: crate::game::api_values::loot_values::dispatch_loot_ability,
            loot_table_load: |context, id, table| {
                if !mod_api::__private::listened(mod_api::HookId::LootTableLoad) {
                    return;
                }
                let reader = horizon_client_render::api_context::LoadReader(context);
                let context = mod_api::OwningLoad::new(
                    horizon_client_render::api_context::load_origin(context.origin()),
                    &reader,
                );
                mod_api::dispatch_loot_table_load(&context, id, table);
            },
            modify_default_components: |context, item, components| {
                if !mod_api::__private::listened(mod_api::HookId::ModifyDefaultComponents) {
                    return;
                }
                let reader = horizon_client_render::api_context::LoadReader(context);
                let context = reader.context();
                mod_api::dispatch_modify_default_components(&context, item, components);
            },
            loot_function: |kind, data, ctx, stack, tags| {
                crate::game::api_values::dispatch_loot_function(kind, data, ctx, stack, tags);
            },
            loot_condition: |kind, data, ctx, holds, tags| {
                crate::game::api_values::dispatch_loot_condition(kind, data, ctx, holds, tags);
            },
        },
    )
    .is_err()
    {
        log::warn!("Native data-load hooks already installed; keeping the first callbacks");
    }
    if horizon_world::native_worldgen_hooks::install(
        horizon_world::native_worldgen_hooks::NativeWorldgenHooks {
            alter_ground: crate::game::api_values::alter_ground,
            on_tree_grow: crate::game::native_tree_grow::on_tree_grow,
            mirror: crate::game::native_mirror::mirror,
            rotate: crate::game::native_rotate::rotate,
            can_survive: crate::game::native_survival::can_survive_v2,
            may_place_on: crate::game::native_survival::may_place_on_v2,
            can_sustain_plant: crate::game::native_survival::can_sustain_plant_v2,
            feature: crate::game::native_worldgen_parts::feature,
        },
    )
    .is_err()
    {
        log::warn!("Native worldgen hooks already installed; keeping the first callbacks");
    }
    if horizon_items::native_enchantment_hooks::install(
        crate::enchantment_levels::get_enchantment_level,
    )
    .is_err()
    {
        log::warn!("The enchantment level hook is already installed; keeping the first");
    }
    // Tank-only fluids a mod declared are in no registry export; the
    // engine's fluid tag check asks here for the ids it may name (#22352).
    horizon_items::items::install_declared_fluids(mod_api::__private::declared_fluid_ids);
    install_client_hooks();
    #[cfg(target_os = "ios")]
    crate::entry::ios_menu_task(2);
    raise_open_file_limit();
    log::info!("Horizon: startup: hooks installed; entering game::run_with");
    if let Err(error) = game::run_with(options, native, packages) {
        // A bad command line is the caller's mistake, not a crash: no report.
        let missing_mods = game::dedicated::is_missing_mods_refusal(error.as_ref());
        let usage = error.is::<game::UsageError>() || missing_mods;
        if is_convert {
            eprintln!("Horizon: {error}");
        } else if !missing_mods {
            log::error!("Horizon: {error}");
        }
        logging::flush();
        // The report's path is the last line on stderr (crash::SAVED_LINE).
        if !usage && !is_convert {
            crash::report_error(&home, side, &*error);
        }
        // Started from Explorer, the console window closes with the game:
        // keep the message on screen until it is read.
        #[cfg(windows)]
        if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
            eprintln!("Press Enter to close.");
            let _ = std::io::stdin().read_line(&mut String::new());
        }
        std::process::exit(if usage {
            game::exit_code::USAGE
        } else {
            game::exit_code::ERROR
        });
    }
    log::info!("Horizon: startup: game loop returned cleanly");
    horizon_hooks::engine::shutdown();
    logging::flush();
    // `/restart`: the world is saved; the supervisor reads this code as "start the game again".
    if game::exit_code::restart_requested() {
        std::process::exit(game::exit_code::RESTART);
    }
}

pub(crate) fn install_client_hooks() {
    game::api_values::install_stack_hooks();
    if !crate::native_client_hooks::install(crate::native_client_hooks::NativeClientHooks {
        menu_still_valid: game::api_values::menu_still_valid,
        menu_still_valid_listens: |menu| {
            mod_api::__private::menu_listens(mod_api::HookId::MenuStillValid, menu)
        },
        blockless_menu_still_valid: game::api_values::blockless_menu_still_valid,
        blockless_menu_still_valid_listens: |menu| {
            mod_api::__private::menu_listens(mod_api::HookId::BlocklessMenuStillValid, menu)
        },
        item_stacked_on_other: |context, event, canceled| {
            game::api_values::stacked_on_other(context, event, canceled);
        },
        living_heal: |context, entity, amount, cancel| {
            if !mod_api::__private::listened(mod_api::HookId::LivingHeal) {
                return;
            }
            let reader = horizon_client_render::api_context::LoopReader(context);
            let context = reader.context();
            mod_api::dispatch_living_heal(&context, entity, amount, cancel);
        },
        living_heal_cause: |context, entity, cause, amount| {
            if !mod_api::__private::listened(mod_api::HookId::LivingHealCause) {
                return;
            }
            let reader = horizon_client_render::api_context::LoopReader(context);
            let context = reader.context();
            mod_api::dispatch_living_heal_cause(&context, entity, cause, amount);
        },
        living_breathe: |context, entity, kind, air, can_breathe, consume, refill| {
            if !mod_api::__private::listened(mod_api::HookId::LivingBreathe) {
                return;
            }
            let reader = horizon_client_render::api_context::LoopReader(context);
            let context = reader.context();
            mod_api::dispatch_living_breathe(
                &context,
                entity,
                kind,
                air,
                can_breathe,
                consume,
                refill,
            );
        },
        player_login_profile: |player, name, properties| {
            if !mod_api::__private::listened(mod_api::HookId::PlayerLoginProfile) {
                return;
            }
            mod_api::dispatch_player_login_profile(player, name, properties);
        },
        connection_accepted: |address, cancel| {
            if !mod_api::__private::listened(mod_api::HookId::ConnectionAccepted) {
                return;
            }
            mod_api::dispatch_connection_accepted(address, cancel);
        },
        player_login_start: |address, name, protocol, host, cancel, reason| {
            use game::api_values::TryIntoEngine;
            if !mod_api::__private::listened(mod_api::HookId::PlayerLoginStart) {
                return;
            }
            let mut api = None;
            mod_api::dispatch_player_login_start(address, name, protocol, host, &mut api, cancel);
            // A reason that cannot be an engine component leaves the plain disconnect.
            *reason = api.and_then(|text: mod_api::Text| text.try_into_engine(&()).ok());
        },
        farmland_trample: |context, entity, pos, state, distance, cancel| {
            if !mod_api::__private::listened(mod_api::HookId::FarmlandTrample) {
                return;
            }
            let reader = horizon_client_render::api_context::LoopReader(context);
            let context = reader.context();
            mod_api::dispatch_farmland_trample(&context, entity, pos, state, distance, cancel);
        },
        has_mods: || !mod_api::__private::mods().is_empty(),
        player_name_format: |context, username, displayname| {
            use game::api_values::{TryIntoApi, TryIntoEngine};
            if !mod_api::__private::listened(mod_api::HookId::PlayerNameFormat) {
                return;
            }
            let reader = horizon_client_render::api_context::LoopReader(context);
            let context = reader.context();
            let (Ok(username), Ok(mut converted)) =
                (username.try_into_api(), displayname.try_into_api())
            else {
                return;
            };
            mod_api::dispatch_player_name_format(&context, &username, &mut converted);
            // A listener result that cannot be an engine component keeps the name.
            if let Ok(engine) = converted.try_into_engine(&()) {
                *displayname = engine;
            }
        },
        player_tab_list_name_format: |context, player, name, display_name| {
            use game::api_values::{TryIntoApi, TryIntoEngine};
            if !mod_api::__private::listened(mod_api::HookId::PlayerTabListNameFormat) {
                return;
            }
            let reader = horizon_client_render::api_context::LoopReader(context);
            let context = reader.context();
            let Ok(mut converted) = display_name.try_into_api() else {
                return;
            };
            mod_api::dispatch_player_tab_list_name_format(&context, player, name, &mut converted);
            if let Ok(engine) = converted.try_into_engine(&()) {
                *display_name = engine;
            }
        },
        living_drown: |context, entity, kind, is_drowning, damage_amount, bubble_count, cancel| {
            if !mod_api::__private::listened(mod_api::HookId::LivingDrown) {
                return;
            }
            let reader = horizon_client_render::api_context::LoopReader(context);
            let context = reader.context();
            mod_api::dispatch_living_drown(
                &context,
                entity,
                kind,
                is_drowning,
                damage_amount,
                bubble_count,
                cancel,
            );
        },
        living_fall: |context, entity, kind, distance, multiplier, cancel| {
            if !mod_api::__private::listened(mod_api::HookId::LivingFall) {
                return;
            }
            let reader = horizon_client_render::api_context::LoopReader(context);
            let context = reader.context();
            mod_api::dispatch_living_fall(&context, entity, kind, distance, multiplier, cancel);
        },
        living_jump: |context, entity, kind| {
            if !mod_api::__private::listened(mod_api::HookId::LivingJump) {
                return;
            }
            let reader = horizon_client_render::api_context::LoopReader(context);
            let context = reader.context();
            mod_api::dispatch_living_jump(&context, entity, kind);
        },
        living_jump_velocity: |context, entity, kind, velocity| {
            if !mod_api::__private::listened(mod_api::HookId::LivingJumpVelocity) {
                return;
            }
            let reader = horizon_client_render::api_context::LoopReader(context);
            let context = reader.context();
            mod_api::dispatch_living_jump_velocity(&context, entity, kind, velocity);
        },
        living_jump_power: |context, entity, kind, power| {
            if !mod_api::__private::listened(mod_api::HookId::LivingJumpPower) {
                return;
            }
            let reader = horizon_client_render::api_context::LoopReader(context);
            let context = reader.context();
            mod_api::dispatch_living_jump_power(&context, entity, kind, power);
        },
        living_speed: |context, entity, kind, speed| {
            if !mod_api::__private::listened(mod_api::HookId::LivingSpeed) {
                return;
            }
            let reader = horizon_client_render::api_context::LoopReader(context);
            let context = reader.context();
            mod_api::dispatch_living_speed(&context, entity, kind, speed);
        },
        living_flying_speed: |context, entity, kind, speed| {
            if !mod_api::__private::listened(mod_api::HookId::LivingFlyingSpeed) {
                return;
            }
            let reader = horizon_client_render::api_context::LoopReader(context);
            let context = reader.context();
            mod_api::dispatch_living_flying_speed(&context, entity, kind, speed);
        },
        can_swim_in_fluid_listened: || {
            mod_api::__private::listened(mod_api::HookId::CanSwimInFluid)
        },
        can_swim_in_fluid: |context, entity, kind, fluid, fire_resistance, can_swim| {
            let reader = horizon_client_render::api_context::LoopReader(context);
            mod_api::dispatch_can_swim_in_fluid(
                &reader.context(),
                entity,
                kind,
                fluid,
                fire_resistance,
                can_swim,
            );
        },
        living_fluid_travel_listened: || {
            mod_api::__private::listened(mod_api::HookId::LivingFluidTravel)
        },
        living_fluid_travel: |call| {
            let reader = horizon_client_render::api_context::LoopReader(call.context);
            mod_api::dispatch_living_fluid_travel(&reader.context(), call.values);
        },
        block_jump_factor: |context, state, factor| {
            crate::game::block_jump_factor(context, state, factor);
        },
        block_speed_factor: |context, state, factor| {
            crate::game::block_speed_factor(context, state, factor);
        },
        is_ladder: |context, entity, pos, state, ladder| {
            crate::game::is_ladder(context, entity, pos, state, ladder);
        },
        makes_open_trapdoor_above_climbable:
            crate::game::native_trapdoor_ladder::makes_open_trapdoor_above_climbable,
        friction: |context, entity, kind, pos, state, friction| {
            crate::game::native_surface::friction(context, entity, kind, pos, state, friction);
        },
        player_stays_on_ground_surface: |context, entity, staying| {
            if !mod_api::__private::listened(mod_api::HookId::PlayerStaysOnGroundSurface) {
                return;
            }
            let reader = horizon_client_render::api_context::LoopReader(context);
            let context = reader.context();
            mod_api::dispatch_player_stays_on_ground_surface(&context, entity, staying);
        },
        ender_entity_teleport: |context, entity, kind, from, target, cancel| {
            if !mod_api::__private::listened(mod_api::HookId::EnderEntityTeleport) {
                return;
            }
            let reader = horizon_client_render::api_context::LoopReader(context);
            let context = reader.context();
            mod_api::dispatch_ender_entity_teleport(&context, entity, kind, from, target, cancel);
        },
        fluid_flow: |context, fluid, pos, flow| {
            if !mod_api::__private::listened(mod_api::HookId::FluidFlow) {
                return;
            }
            let reader = horizon_client_render::api_context::LoopReader(context);
            let context = reader.context();
            mod_api::dispatch_fluid_flow(&context, fluid, pos, flow);
        },
        sound_type: crate::game::native_block_sounds::sound_type,
        sound_type_v2: crate::game::native_block_sounds::sound_type_v2,
        can_grindstone_repair: crate::game::native_item_menu_parts::can_grindstone_repair,
        is_combine_repairable: crate::game::native_item_menu_parts::is_combine_repairable,
        can_fit_inside_container_items:
            crate::game::native_item_menu_parts::can_fit_inside_container_items,
        crafting_recipe_choice_listens: crate::game::native_recipe_choice::listens,
        crafting_recipe_choice: crate::game::native_recipe_choice::choose,
        max_stack_size: crate::game::native_item_menu_parts::max_stack_size,
    }) {
        log::warn!("Native client hooks already installed; keeping the first callbacks");
    }
}

/// The JVM raises its open-file limit to the hard limit as it starts
/// (`-XX:+MaxFDLimit`, on by default), so a vanilla server may hold as many
/// sockets and region files as the host allows, not the soft default (often
/// 1024 in a container). The same here; macOS caps it at `OPEN_MAX`, as the
/// JVM does there.
fn raise_open_file_limit() {
    #[cfg(unix)]
    {
        use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
        let limit = getrlimit(Resource::Nofile);
        let hard = if cfg!(target_os = "macos") {
            Some(limit.maximum.map_or(10_240, |h| h.min(10_240)))
        } else {
            limit.maximum
        };
        let raised = match (limit.current, hard) {
            (Some(soft), Some(hard)) => hard > soft,
            (Some(_), None) => true,
            (None, _) => false,
        };
        if raised {
            let to = Rlimit {
                current: hard,
                maximum: limit.maximum,
            };
            match setrlimit(Resource::Nofile, to) {
                Ok(()) => log::info!(
                    "Open file limit raised from {:?} to {hard:?}",
                    limit.current
                ),
                Err(e) => log::warn!("Open file limit stays at {:?}: {e}", limit.current),
            }
        }
    }
}

#[cfg(target_os = "ios")]
static IOS_TOUCH_HUB: AtomicBool = AtomicBool::new(false);

/// The shell's floating bubble opened or closed the in-game touch settings.
#[cfg(target_os = "ios")]
pub fn set_ios_touch_hub(open: bool) {
    IOS_TOUCH_HUB.store(open, Ordering::SeqCst);
}

#[cfg(target_os = "ios")]
pub fn ios_touch_hub_open() -> bool {
    IOS_TOUCH_HUB.load(Ordering::SeqCst)
}

#[cfg(target_os = "ios")]
static IOS_HUB_ACTION: AtomicU32 = AtomicU32::new(0);

/// What the panel asked the shell to do: 1 toggle the virtual mouse, 2 close.
#[cfg(target_os = "ios")]
pub fn request_ios_hub_action(action: u32) {
    IOS_HUB_ACTION.store(action, Ordering::SeqCst);
}

#[cfg(target_os = "ios")]
pub fn take_ios_hub_action() -> u32 {
    IOS_HUB_ACTION.swap(0, Ordering::SeqCst)
}

#[cfg(target_os = "ios")]
static IOS_HUB_VALUE: AtomicU64 = AtomicU64::new(0);

/// What the panel asked the shell to change: a kind in the low 16 bits, the
/// value's bits above (1 = the virtual mouse's speed).
#[cfg(target_os = "ios")]
pub fn push_ios_hub_value(kind: u16, value: f32) {
    IOS_HUB_VALUE.store(
        u64::from(kind) | (u64::from(value.to_bits()) << 16),
        Ordering::SeqCst,
    );
}

#[cfg(target_os = "ios")]
pub fn take_ios_hub_value() -> u64 {
    IOS_HUB_VALUE.swap(0, Ordering::SeqCst)
}

#[cfg(target_os = "ios")]
static IOS_VIRTUAL_MOUSE_SPEED: AtomicU32 = AtomicU32::new(0);

/// The shell's virtual mouse speed, so the panel can show the real value.
#[cfg(target_os = "ios")]
pub fn set_ios_virtual_mouse_speed(speed: f32) {
    IOS_VIRTUAL_MOUSE_SPEED.store(speed.to_bits(), Ordering::SeqCst);
}

#[cfg(target_os = "ios")]
pub fn ios_virtual_mouse_speed() -> f32 {
    f32::from_bits(IOS_VIRTUAL_MOUSE_SPEED.load(Ordering::SeqCst))
}

#[cfg(test)]
mod installation_tests {
    #[test]
    fn refused_install_names_all_mods_and_only_failed_targets() {
        assert_eq!(
            super::installation_refusals(&[
                ("game::tick", &["first", "second"], false),
                ("game::other", &["third"], true)
            ]),
            vec![
                "Horizon: first, second: game::tick: a patched copy was already installed; the game was not started"
            ]
        );
        assert!(super::installation_refusals(&[]).is_empty());
    }
}

#[cfg(target_os = "ios")]
pub static DISPLAY_HINT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
