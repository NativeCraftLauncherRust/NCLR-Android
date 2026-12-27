//! The loading screen while the resources load (`Loading`), the window's app before the game
//! takes over (`App`), and the checks a start makes first: missing or damaged prepared files,
//! an unclean last exit, a fullscreen the window system could not show.
use super::*;
#[path = "loading_screen/app_hook.rs"]
pub(in crate::game) mod app_hook;
use app_hook::GameApp;

/// The loading screen's heartbeat for the iOS port: the last line before a
/// freeze says whether it was still looping and whether rest was ready.
static LOADING_HEARTBEAT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The window system ended the event loop with a failure (on Linux, a compositor dropping the
/// connection after a protocol error) while fullscreen was on: the next start opens windowed, so a
/// fullscreen the system can't show doesn't crash every launch (#2904).
pub(super) fn leave_fullscreen_after(
    result: &std::result::Result<(), EventLoopError>,
    settings: &mut Settings,
) {
    if !cfg!(target_os = "ios")
        && matches!(result, Err(EventLoopError::ExitFailure(_)))
        && settings.fullscreen
    {
        settings.fullscreen = false;
        settings.save(&Game::options_path());
        log::warn!(
            "the window system closed the game in fullscreen; the next start opens windowed"
        );
    }
}

pub(super) fn run_event_loop(mut game: Game<'_>) -> Result<()> {
    // Synchronous launches have no Loading window or progress stream.
    #[cfg(target_os = "ios")]
    crate::entry::ios_report_boot_stage(11);
    if game.options.headless {
        // No display to open winit's loop on: the game's own loop.
        game.run_headless();
        // narrator::start ran for it too (options.txt's narrator setting).
        narrator::stop();
        let result =
            write_report(&game).and_then(|()| game.error.take().map_or(Ok(()), |e| Err(e.boxed())));
        if game.options.is_client_start() {
            game.native_client_stopped();
            game.native_game_shutting_down();
        }
        return result;
    }
    let mut app = app_hook::app_for(game);
    #[cfg(target_os = "ios")]
    let result = crate::android_entry::event_loop()?.run_app(&mut ios_lifecycle::Guard::new(&mut app));
    #[cfg(not(target_os = "ios"))]
    let result = crate::android_entry::event_loop()?.run_app(&mut app);
    game = app.into_game();
    narrator::stop();
    leave_fullscreen_after(&result, &mut game.settings);
    let result = result
        .map_err(Into::into)
        .and_then(|()| write_report(&game))
        .and_then(|()| game.error.take().map_or(Ok(()), |e| Err(e.boxed())));
    if game.options.is_client_start() {
        game.native_client_stopped();
        game.native_game_shutting_down();
    }
    result
}

/// The loading screen's state while the worker loads the resources.
pub(super) struct Loading {
    pub(super) window: Option<Arc<Window>>,
    pub(super) renderer: Option<Renderer>,
    /// The boot screen's atlas, until the pack's GUI atlas replaces it.
    pub(super) boot: horizon_client::hud::HudAtlas,
    pub(super) gui: Option<UiResources>,
    pub(super) settings: Settings,
    pub(super) fullscreen: horizon_client::window::FullscreenState,
    pub(super) video_modes: horizon_client::window::VideoModeList,
    pub(super) options: Option<Options>,
    pub(super) vanilla_root: PathBuf,
    pub(super) pack_error: Option<String>,
    pub(super) started: Instant,
    pub(super) panorama_rotation: horizon_client::gfx::panorama::Rotation,
    pub(super) progress: Progress,
    pub(super) receiver: Receiver<LoaderMsg>,
    pub(super) loaded: Option<std::result::Result<Loaded, String>>,
    /// The loader's `Done` arrived: its channel closing afterwards is expected.
    pub(super) delivered: bool,
    pub(super) handle: Option<JoinHandle<()>>,
    pub(super) shown: bool,
    /// When the menu bundle arrived (`set_ui`), and whether a title frame with
    /// it was presented since: the world renderer waits for that frame
    /// (`ready_for_handoff`).
    pub(super) ui_at: Option<Instant>,
    pub(super) title_drawn: bool,
    pub(super) menu: startup_menu::StartupMenu,
    pub(super) error: Option<Box<dyn std::error::Error>>,
}
/// How long the handoff waits for the first title frame before building the
/// world renderer anyway (a hidden window may never be asked to redraw).
pub(super) const TITLE_FRAME_WAIT: Duration = Duration::from_secs(1);
impl Loading {
    /// Whether the background load of the world tables (`Resources::rest`) has
    /// finished, or there is nothing to wait for. The title reads those tables as
    /// soon as it draws (its music, the recipes behind "Create World"), and
    /// `Resources::rest` waits on the render thread until they are published. On a
    /// phone's storage that wait froze input, music and menus for seconds after the
    /// title appeared, so the game is handed over only once the loader is done.
    pub(super) fn rest_ready(&self) -> bool {
        self.loaded
            .as_ref()
            .and_then(|loaded| loaded.as_ref().ok())
            .and_then(|loaded| loaded.rest_loader.as_ref())
            .is_none_or(|loader| loader.ready().unwrap_or(false))
    }
    /// The world renderer is built on the main thread, so building it before
    /// the title is on the screen holds the title back by that build. Wait for
    /// one title frame first, unless a world is waiting to open.
    pub(super) fn ready_for_handoff(&self) -> bool {
        self.rest_ready()
            && (self.title_drawn
                || self.menu.pending.is_some()
                || self.ui_at.is_none_or(|at| at.elapsed() >= TITLE_FRAME_WAIT))
    }
    /// `start_game` joins the world resources before the mods hear `client_setup`, and that join
    /// blocks the event loop. The game takes over only once their worker is done, so the title
    /// keeps answering meanwhile (#21696). A failed worker is done as well: the join reports it.
    fn world_resources_done(&self) -> bool {
        match &self.loaded {
            Some(Ok(loaded)) => loaded
                .rest_loader
                .as_ref()
                .is_none_or(|loader| loader.handle.is_finished()),
            _ => true,
        }
    }
    pub(super) fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        log::info!("Horizon: startup: resumed; creating the window");
        // The Window constructor: created fullscreen when options.txt or --fullscreen says so.
        let fullscreen =
            self.settings.fullscreen || self.options.as_ref().is_some_and(|o| o.fullscreen);
        let size = self
            .options
            .as_ref()
            .map_or([1280, 720], |o| o.window_size)
            .map(f64::from);
        self.fullscreen = horizon_client::window::FullscreenState::new(fullscreen);
        let attributes =
            horizon_client::window::with_icon(Window::default_attributes().with_title("NCLR"));
        // NCLR: the home bar auto-hides; both system edges stay deferred, so a
        // thumb at the bottom (or the top) reaches the game before the
        // system's own swipe leaves it.
        #[cfg(target_os = "ios")]
        let attributes = {
            use winit::platform::ios::{ScreenEdge, WindowAttributesExtIOS};
            attributes
                .with_prefers_home_indicator_hidden(true)
                .with_preferred_screen_edges_deferring_system_gestures(
                    ScreenEdge::BOTTOM | ScreenEdge::TOP,
                )
        };
        // Wayland names the window by its app id, which the horizon.desktop entry matches.
        #[cfg(target_os = "linux")]
        let attributes = winit::platform::wayland::WindowAttributesExtWayland::with_name(
            attributes, "horizon", "horizon",
        );
        // `--offscreen` renders into a texture: its window would only show white.
        let window_step = startup::step("window.create");
        let window = match event_loop.create_window(
            attributes
                .with_inner_size(winit::dpi::LogicalSize::new(size[0], size[1]))
                .with_fullscreen(fullscreen.then_some(winit::window::Fullscreen::Borderless(None)))
                .with_visible(!self.options.as_ref().is_some_and(|o| o.offscreen)),
        ) {
            Ok(w) => {
                log::info!("Horizon: startup: window created");
                Arc::new(w)
            },
            Err(e) => {
                self.error = Some(e.into());
                event_loop.exit();
                return;
            }
        };
        horizon_client::window::settle_created_fullscreen(&window, fullscreen);
        #[cfg(target_os = "windows")]
        if let Some(hwnd) = hwnd(&window) {
            horizon_threads::system_menu::suppress(hwnd);
        }
        drop(window_step);
        // The renderer takes seconds to build and winit's window sits white
        // until the first frame presents, so paint the boot screen on it and
        // keep repainting it as the console's lines arrive; the wgpu frames
        // redraw the same design when they start. GDI is unsafe:
        // horizon-threads holds it (this crate forbids unsafe code).
        #[cfg(target_os = "windows")]
        // In the fonts given to `menu_style`; with none, the window stays as it is.
        let boot_paint_stop = hwnd(&window)
            .zip(horizon_client::menu_style::get().fonts)
            .map(|(hwnd, fonts)| {
                let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                let repaint_stop = stop.clone();
                std::thread::spawn(move || {
                    while !repaint_stop.load(std::sync::atomic::Ordering::Relaxed) {
                        horizon_threads::boot_paint::paint(
                            hwnd,
                            fonts.semibold,
                            fonts.mono,
                            &horizon_client::logging::recent_lines(),
                        );
                        std::thread::sleep(std::time::Duration::from_millis(300));
                    }
                });
                stop
            });
        self.boot_renderer(window, #[cfg(target_os = "windows")] boot_paint_stop);
        if self.error.is_some() {
            event_loop.exit();
        }
    }

    fn boot_renderer(
        &mut self,
        window: Arc<Window>,
        #[cfg(target_os = "windows")] boot_paint_stop: Option<Arc<std::sync::atomic::AtomicBool>>,
    ) {
        let offscreen = self.options.as_ref().is_some_and(|o| o.offscreen);
        let boot_step = startup::step("renderer.boot");
        log::info!("Horizon: startup: building the boot renderer");
        match loading_renderer(
            window.clone(),
            offscreen,
            Some(&self.boot),
            None,
            None,
            self.settings.horizon.effective_api(),
            shader_packs::picked_pack_shape(&self.settings).ray_tracing,
            self.settings.horizon.ray_tracing,
        ) {
            Ok(r) => {
                log::info!("Horizon: startup: boot renderer ready");
                #[cfg(target_os = "ios")]
                crate::entry::ios_menu_task(7);
                self.renderer = Some(r)
            },
            Err(e) => {
                #[cfg(target_os = "windows")]
                if let Some(stop) = &boot_paint_stop {
                    stop.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                self.error = Some(e);
                return;
            }
        }
        drop(boot_step);
        // The wgpu frames take the window over: stop the boot paint thread
        // before the first one presents.
        #[cfg(target_os = "windows")]
        if let Some(stop) = &boot_paint_stop {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }

        self.window = Some(window);
    }
    pub(super) fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        id: WindowId,
        mut event: WindowEvent,
    ) {
        if self.window.as_ref().is_none_or(|w| w.id() != id) {
            return;
        }
        follow_keymap(&mut event);
        if let Err(error) = self.menu_event(event_loop, event) {
            self.error = Some(error);
            event_loop.exit();
        }
    }
    /// The menu bundle arrived: rebuild the loading screen with the real atlas
    /// and title panorama.
    pub(super) fn set_ui(
        &mut self,
        gui: UiResources,
        root: PathBuf,
        source: horizon_assets::resource_source::ResourceSource,
    ) {
        log::info!(
            "Horizon: loading the title artwork after {} ms",
            self.started.elapsed().as_millis()
        );
        let additional = self
            .options
            .as_ref()
            .map_or_else(Vec::new, |options| pack_finders::data_packs(&options.mods));
        super::startup_menu::list_menu_mods(&mut self.settings.mods);
        self.menu
            .set_root(root, source, &self.settings, additional.into(), &gui.splashes);
        self.gui = Some(gui);
        self.title_drawn = false;
        horizon_client::ui_theme::reset_atlas();
        self.apply_menu_settings();
        let Some(window) = self.window.clone() else {
            return;
        };
        let offscreen = self.options.as_ref().is_some_and(|o| o.offscreen);
        if let Some(renderer) = &mut self.renderer {
            renderer.release_surface();
        }
        let bundle = self.gui.as_ref().expect("the menu bundle was just set");
        let _step = startup::step("renderer.title_artwork");
        match loading_renderer(
            window,
            offscreen,
            Some(&bundle.atlas),
            Some(&bundle.panorama),
            self.renderer.as_ref(),
            self.settings.horizon.effective_api(),
            shader_packs::picked_pack_shape(&self.settings).ray_tracing,
            self.settings.horizon.ray_tracing,
        ) {
            Ok(r) => {
                self.renderer = Some(r);
                // The GPU holds the atlas now: keep its copy compressed until the world
                // renderer reads it at the handoff, as the game does after its first frame.
                if let Some(gui) = &mut self.gui {
                    gui.atlas.pack_pixels();
                    #[cfg(target_os = "ios")]
                    crate::entry::ios_menu_task(8);
                }
            }
            Err(e) => self.error = Some(e),
        }
        // The title frame's wait starts once its renderer is built.
        self.ui_at = Some(Instant::now());
    }
    pub(super) fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // The loop may run once more after exit(): keep the first error, the
        // one that ended loading.
        if self.error.is_some() {
            event_loop.exit();
            return;
        }
        if horizon_threads::stop_requests() > 0 {
            // No world is open yet: nothing to save.
            event_loop.exit();
            return;
        }
        #[cfg(target_os = "ios")]
        crate::entry::ios_report_boot_stage(self.progress.checkpoint().0.min(9) + 1);
        let beat = LOADING_HEARTBEAT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if beat % 120 == 0 {
            // The loading screen allocates heavily on its worker; hand the
            // pages it has already freed back to the system every second of
            // iOS loading instead of waiting for a memory warning that may
            // only arrive once the process is already at its limit.
            #[cfg(target_os = "ios")]
            horizon_threads::release_everywhere();
            let rest_ready = self.rest_ready();
            log::info!(
                "Horizon: iOS loading {beat} title_drawn={} loaded={} rest_ready={rest_ready}",
                self.title_drawn,
                self.loaded.is_some(),
            );
        }
        if let Err(error) = self.poll_menu_resources() {
            self.error = Some(error);
            event_loop.exit();
            return;
        }
        self.poll_menu_realms(event_loop);
        if self.title_drawn
            && self
                .options
                .as_ref()
                .is_some_and(|o| o.benchmark.is_none() && !o.offscreen)
        {
            super::graphics_tuning::ready_at_title(&self.vanilla_root, &self.settings);
        }
        if let Some((redraw, next)) = super::graphics_tuning::title_redraw() {
            if redraw && let Some(w) = &self.window {
                w.request_redraw();
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(next));
            return;
        }
        if let Some(w) = &self.window {
            if self.options.as_ref().is_some_and(|o| o.offscreen) || cfg!(target_os = "ios") {
                self.draw();
            } else {
                w.request_redraw();
            }
        }
        // Match the game loop: iOS presents at the display's refresh rate.
        event_loop.set_control_flow(ControlFlow::Poll);
    }
    pub(super) fn draw(&mut self) {
        let Some(size) = self
            .renderer
            .as_ref()
            .map(|r| [r.config.width, r.config.height])
        else {
            return;
        };
        let mut batch = HudBatch::new(size, self.settings.gui_scale_inputs());
        self.draw_menu(&mut batch);
        self.menu.frame_drawn((batch.width, batch.height));
        let mut frame = loading_frame(&batch);
        frame.yaw = self.panorama_rotation.update(
            self.started.elapsed().as_secs_f32(),
            self.settings.file.double("panoramaScrollSpeed") as f32,
        );
        if let Some(renderer) = &mut self.renderer {
            match renderer.render(&frame) {
                Ok(true) if self.gui.is_some() && self.menu.pending.is_none() => {
                    self.title_drawn = true;
                    #[cfg(target_os = "ios")]
                    crate::entry::ios_report_boot_stage(11);
                }
                Ok(_) => {}
                Err(e) => log::warn!("Horizon: loading screen frame failed: {e}"),
            }
        }
        #[cfg(target_os = "ios")]
        if self.title_drawn {
            crate::entry::ios_menu_task(9);
        }
        if !self.shown {
            self.shown = true;
            startup::mark("loading_screen.shown");
            log::info!(
                "Horizon: loading screen shown after {} ms",
                self.started.elapsed().as_millis()
            );
        }
    }
    fn finish<'session>(
        &mut self,
        res: &'session Arc<Resources>,
        mut loaded: Loaded,
    ) -> Result<Option<Running<'session>>> {
        let handoff_at = Instant::now();
        let mut options = self.options.take().ok_or("loading already finished")?;
        options.resources = loaded.root.clone();
        // StartupMenu owns world selection until it can hand it to Game.
        options.world = None;
        options.server = None;
        let gui = self.gui.take().ok_or("missing menu bundle")?;
        let window = self.window.clone().ok_or("window closed")?;
        // Keep the loader's device and swap in the real textures in one step. The loading
        // screen draws no frame after this: its atlas texture is freed before the world
        // renderer uploads its own, so a phone never holds both (#15608).
        let mut previous = self.renderer.take();
        if let Some(renderer) = &mut previous {
            renderer.release_surface();
            if let Some(atlas) = &renderer.hud.atlas_texture {
                atlas.destroy();
            }
        }
        let renderer_at = Instant::now();
        let renderer = startup::time("renderer.world", || {
            build_renderer(
                window.clone(),
                options.offscreen,
                &loaded.pack,
                &gui,
                previous.as_ref(),
                loaded.renderer_cpu,
                self.settings.horizon.effective_api(),
                self.settings.horizon.translucent_batching,
                self.settings.vsync,
                &self.settings.horizon,
                shader_packs::picked_pack_shape(&self.settings),
                previous
                    .as_ref()
                    .map(|r| r.display_reading())
                    .unwrap_or_default(),
                (
                    self.settings.file.int("textureFiltering"),
                    self.settings.file.int("maxAnisotropyBit"),
                ),
            )
        })?;
        log::info!(
            "Horizon: world renderer ready after {} ms",
            self.started.elapsed().as_millis()
        );
        let renderer_ms = renderer_at.elapsed().as_millis();
        // Audio is created on the main thread, after the core is ready.
        let audio = if !options.execution_role.is_client() {
            Audio::silent(&loaded.pack.source)
        } else {
            Audio::with_device(
                &loaded.pack.source,
                &self.settings.sound_device,
                self.settings.directional_audio(),
            )
        };
        // The menu read its language from the prepared root alone (`set_root`) and
        // `load_resources` skips it on this path: read it again with the mods' layers, in the
        // language picked in the menu.
        horizon_client::lang::set(horizon_client::lang::Language::load(
            &[&loaded.pack.source],
            &horizon_client::lang::code(),
        ));
        let pack_error = loaded.pack_error.or_else(|| self.pack_error.take());
        let game_at = Instant::now();
        let game_step = startup::step("handoff.start_game");
        let Some(mut game) = start_game(
            res,
            loaded.pack,
            gui,
            options,
            pack_error,
            audio,
            self.vanilla_root.clone(),
            self.started,
            loaded.rest_loader,
            Some(self.settings.clone()),
            loaded.game_cpu,
            std::mem::take(&mut loaded.client_applies),
            loaded.entity_models,
        )?
        else {
            return Ok(None);
        };
        drop(game_step);
        let game_ms = game_at.elapsed().as_millis();
        game.renderer = Some(renderer);
        game.apply_first_launch_preset();
        game.resize_state = Some(game.resize_state_of(window.inner_size()));
        game.window = Some(window);
        game.world_renderer_ready = true;
        game.fullscreen = self.fullscreen;
        game.panorama_rotation = self.panorama_rotation;
        self.menu.handoff(&mut game);
        if game.title.is_some() && game.options.benchmark.is_none() && !game.options.offscreen {
            super::graphics_tuning::ready_at_title(&self.vanilla_root, &game.settings);
        }
        game.apply_settings();
        game.previous = Instant::now();
        // Minecraft.onGameLoadFinished: a start that made it this far is clean.
        game.settings.file.set(
            "startedCleanly",
            horizon_client::options_file::V::Bool(true),
        );
        game.settings.save(&Game::options_path());
        log::info!(
            "Horizon: startup handoff {} ms (renderer {} ms, start_game {} ms)",
            handoff_at.elapsed().as_millis(),
            renderer_ms,
            game_ms
        );
        Ok(Some(app_hook::app_for(game)))
    }
}

type Running<'a> = Box<dyn GameApp<'a> + 'a>;

// The game borrows collision and motion tables. Drop it before the last Arc,
// instead of leaking the entire resources bundle for every restart.
self_cell::self_cell! {
    pub(super) struct OwnedGame {
        owner: Arc<Resources>,
        #[not_covariant]
        dependent: Running,
    }
}

pub(super) struct Restart {
    window: Arc<Window>,
    options: Options,
    root: PathBuf,
}

enum WindowTarget<'s, 'a> {
    Loading(&'s mut Loading),
    Ready(&'s mut Running<'a>),
}

/// The application: the loading screen until the resources are ready, then
/// the game itself, on the same event loop and window.
pub(super) enum App {
    Dormant(Box<Restart>),
    Loading(Box<Loading>),
    Ready(OwnedGame),
}
#[cfg(any(target_os = "ios", target_os = "android"))]
fn touch_as_mouse(event: &WindowEvent, offset: (f64, f64)) -> Option<Vec<WindowEvent>> {
    let WindowEvent::Touch(touch) = event else {
        return None;
    };
    let device_id = touch.device_id.clone();
    let position =
        winit::dpi::PhysicalPosition::new(touch.location.x - offset.0, touch.location.y - offset.1);
    let cursor = WindowEvent::CursorMoved {
        device_id: device_id.clone(),
        position,
    };
    Some(match touch.phase {
        winit::event::TouchPhase::Started => vec![
            cursor,
            WindowEvent::MouseInput {
                device_id,
                state: winit::event::ElementState::Pressed,
                button: winit::event::MouseButton::Left,
            },
        ],
        winit::event::TouchPhase::Moved => vec![cursor],
        winit::event::TouchPhase::Ended | winit::event::TouchPhase::Cancelled => {
            vec![
                cursor,
                WindowEvent::MouseInput {
                    device_id,
                    state: winit::event::ElementState::Released,
                    button: winit::event::MouseButton::Left,
                },
            ]
        }
    })
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn touch_as_mouse(_event: &WindowEvent, _offset: (f64, f64)) -> Option<Vec<WindowEvent>> {
    None
}

/// A menu's synthetic mouse press owns its finger through screen transitions.
fn route_menu_mouse_touch(
    owner: &mut Option<u64>,
    id: u64,
    phase: winit::event::TouchPhase,
    menu: bool,
) -> bool {
    use winit::event::TouchPhase;
    if phase == TouchPhase::Started {
        if !menu || owner.is_some() {
            return false;
        }
        *owner = Some(id);
    }
    if *owner != Some(id) {
        return false;
    }
    if matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled) {
        *owner = None;
    }
    true
}

#[cfg(test)]
mod menu_mouse_tests {
    use super::route_menu_mouse_touch;
    use winit::event::TouchPhase::*;

    #[test]
    fn menu_release_reaches_mouse_after_entering_the_world() {
        for release in [Ended, Cancelled] {
            let mut owner = None;
            assert!(route_menu_mouse_touch(&mut owner, 1, Started, true));
            assert!(route_menu_mouse_touch(&mut owner, 1, Moved, false));
            assert!(route_menu_mouse_touch(&mut owner, 1, release, false));
            assert_eq!(owner, None);
            assert!(!route_menu_mouse_touch(&mut owner, 2, Started, false));
            assert!(!route_menu_mouse_touch(&mut owner, 2, Ended, false));
        }
    }

    #[test]
    fn other_fingers_cannot_release_or_replace_the_menu_mouse() {
        let mut owner = None;
        assert!(route_menu_mouse_touch(&mut owner, 1, Started, true));
        assert!(!route_menu_mouse_touch(&mut owner, 2, Started, true));
        assert!(!route_menu_mouse_touch(&mut owner, 2, Ended, false));
        assert_eq!(owner, Some(1));
        assert!(route_menu_mouse_touch(&mut owner, 1, Ended, false));
        assert!(route_menu_mouse_touch(&mut owner, 2, Started, true));
        assert!(route_menu_mouse_touch(&mut owner, 2, Cancelled, true));
        assert_eq!(owner, None);
    }

    #[test]
    fn world_touch_never_becomes_a_menu_mouse_release() {
        let mut owner = None;
        assert!(!route_menu_mouse_touch(&mut owner, 1, Started, false));
        assert!(!route_menu_mouse_touch(&mut owner, 1, Moved, true));
        assert!(!route_menu_mouse_touch(&mut owner, 1, Ended, true));
        assert_eq!(owner, None);
    }
}

/// An app may be inactive while the shell keeps its network session alive.
/// WillEnterForeground only unoccludes the window. Wait for DidBecomeActive
/// (winit Resumed) before allowing the next frame.
#[cfg(any(target_os = "ios", test))]
#[derive(Default)]
struct IosPause {
    inactive: bool,
}

#[cfg(any(target_os = "ios", test))]
impl IosPause {
    fn enter(&mut self) -> bool {
        !std::mem::replace(&mut self.inactive, true)
    }

    fn leave(&mut self) -> bool {
        std::mem::take(&mut self.inactive)
    }

    fn blocks(&self, event: &WindowEvent) -> bool {
        self.inactive && matches!(event, WindowEvent::RedrawRequested | WindowEvent::Resized(_)
            | WindowEvent::ScaleFactorChanged { .. })
    }
}

#[cfg(test)]
#[test]
fn ios_activation_is_the_only_way_to_restart_drawing() {
    let mut pause = IosPause::default();
    let redraw = WindowEvent::RedrawRequested;
    let resize = WindowEvent::Resized(winit::dpi::PhysicalSize::new(960, 448));
    assert!(!pause.leave()); // initial launch
    for _ in 0..3 {
        assert!(pause.enter());
        assert!(!pause.enter()); // Suspended followed by Occluded(true)
        assert!(pause.blocks(&redraw));
        assert!(pause.blocks(&resize));
        assert!(!pause.blocks(&WindowEvent::CloseRequested));
        assert!(!pause.blocks(&WindowEvent::Occluded(false)));
        assert!(pause.blocks(&redraw));
        assert!(pause.leave());
        assert!(!pause.leave());
        assert!(!pause.blocks(&redraw));
        assert!(!pause.blocks(&resize));
    }
}

#[cfg(target_os = "ios")]
pub(super) mod ios_lifecycle {
    use super::*;

    use crate::entry::ios_launcher;

    // A title click can race a queued world entry or a save. Do not close
    // storage here. Only the existing save/disconnect path may do that.
    fn park_title(game: &mut Game<'_>, event_loop: &ActiveEventLoop) -> bool {
        if game.title.is_none()
            || game.options.split_guest
            || game.error.is_some()
            || game.client_quit.get() != ClientQuit::Running
            || game.pending_save.is_some()
            || game.session_lock.is_some()
            || game.world_adopted
            || game.player.is_some()
            || game.pending_entry.is_some()
            || game.creation_job.is_some()
            || game.integrated_starting.is_some()
            || game.integrated.is_some()
            || game.remote.is_some()
            || game.serving.is_some()
            || game.lan.is_some()
            || game.pack_reload.is_some()
            || game.pending_pack_reload
            || game.pending_mod_export()
            || game.screenshot_outstanding()
        {
            return false;
        }
        game.clear_native_touch_panel_input(event_loop);
        game.stop_audio_for_close();
        game.audio.ios_release_output();
        true
    }

    struct Session<'a, A>(&'a mut A, &'a ActiveEventLoop);

    impl<A: Host> ios_launcher::Host for Session<'_, A> {
        fn park(&mut self) -> bool {
            if !self.0.park_title(self.1) {
                return false;
            }
            horizon_threads::release_everywhere();
            true
        }

        fn wake(&mut self) -> bool {
            if !self.0.restart(self.1) {
                return false;
            }
            self.1.set_control_flow(ControlFlow::Poll);
            true
        }
    }

    trait Host: ApplicationHandler {
        fn draining_loader(&mut self) -> bool { false }
        fn park_title(&mut self, event_loop: &ActiveEventLoop) -> bool;
        fn restart(&mut self, event_loop: &ActiveEventLoop) -> bool;
        fn with_renderer(&mut self, f: impl FnOnce(&mut Renderer));
        fn reset_frame_clock(&mut self);
    }

    impl Host for App {
        fn draining_loader(&mut self) -> bool {
            let App::Loading(l) = self else { return false };
            if l.menu.pending.is_some() || l.menu.reload_packs || l.error.is_some() {
                return false;
            }
            if let Err(e) = l.poll_menu_resources() {
                l.error = Some(e);
                return false;
            }
            !l.delivered || !l.world_resources_done()
        }

        fn park_title(&mut self, event_loop: &ActiveEventLoop) -> bool {
            let next = match self {
                App::Dormant(_) => return false,
                App::Loading(l) => {
                    if l.menu.pending.is_some() || l.menu.reload_packs || !l.delivered
                        || !l.world_resources_done() || l.error.is_some() {
                        return false;
                    }
                    let (Some(window), Some(options)) = (l.window.clone(), l.options.clone()) else {
                        return false;
                    };
                    if let Some(handle) = l.handle.take() {
                        let _ = handle.join();
                    }
                    Some(Restart { window, options, root: l.vanilla_root.clone() })
                }
                App::Ready(cell) => cell.with_dependent_mut(|_, app| {
                    let game = app.game();
                    let window = game.window.clone()?;
                    if !park_title(game, event_loop) {
                        return None;
                    }
                    let root = game.ui.vanilla_root.clone();
                    let mut options = game.options.clone();
                    options.resources = root.clone();
                    options.quick_play = None;
                    app.exiting(event_loop);
                    app.game().native_client_stopped();
                    app.game().native_game_shutting_down();
                    Some(Restart { window, options, root })
                }),
            };
            let Some(next) = next else { return false };
            self.with_renderer(|r| {
                r.ios_pause_rendering();
                r.release_surface();
                r.release_settled_memory();
            });
            *self = App::Dormant(Box::new(next));
            narrator::stop();
            log::info!("NCLR: game session dropped");
            true
        }

        fn restart(&mut self, _: &ActiveEventLoop) -> bool {
            let App::Dormant(next) = self else { return false };
            let settings = Settings::load(&Game::options_path());
            crate::entry::ios_menu_tasks(true);
            crate::entry::ios_menu_task(0);
            let mut loading = match resource_loader::new_loading(
                next.options.clone(), settings, next.root.clone(), None, Instant::now(),
            ) {
                Ok(l) => l,
                Err(e) => {
                    log::error!("NCLR: session restart failed: {e}");
                    return false;
                }
            };
            loading.boot_renderer(next.window.clone());
            if let Some(e) = loading.error.take() {
                log::error!("NCLR: renderer restart failed: {e}");
                return false;
            }
            narrator::start(&loading.settings);
            next.window.request_redraw();
            *self = App::Loading(loading);
            log::info!("NCLR: fresh game session started");
            true
        }

        fn with_renderer(&mut self, f: impl FnOnce(&mut Renderer)) {
            match self {
                App::Dormant(_) => {}
                App::Loading(l) => { if let Some(r) = l.renderer.as_mut() { f(r); } }
                App::Ready(cell) => cell.with_dependent_mut(|_, app| {
                    if let Some(r) = app.game().renderer.as_mut() { f(r); }
                }),
            }
        }

        fn reset_frame_clock(&mut self) {
            if let App::Ready(cell) = self {
                cell.with_dependent_mut(|_, app| {
                    let game = app.game();
                    game.clock.reset();
                    game.previous = Instant::now();
                });
            }
        }
    }

    impl<'a> Host for Box<dyn GameApp<'a> + 'a> {
        fn park_title(&mut self, event_loop: &ActiveEventLoop) -> bool {
            // Synchronous harnesses have no loader to construct a replacement.
            let _ = event_loop;
            false
        }

        fn restart(&mut self, _: &ActiveEventLoop) -> bool { false }

        fn with_renderer(&mut self, f: impl FnOnce(&mut Renderer)) {
            if let Some(r) = self.game().renderer.as_mut() { f(r); }
        }

        fn reset_frame_clock(&mut self) {
            let game = self.game();
            game.clock.reset();
            game.previous = Instant::now();
        }
    }

    pub(in crate::game) struct Guard<'a, A> {
        app: &'a mut A,
        pause: IosPause,
    }

    impl<'a, A> Guard<'a, A> {
        pub(in crate::game) fn new(app: &'a mut A) -> Self {
            Self { app, pause: IosPause::default() }
        }
    }

    impl<A: Host> ApplicationHandler for Guard<'_, A> {
        fn suspended(&mut self, event_loop: &ActiveEventLoop) {
            if ios_launcher::sleeping() || !self.pause.enter() {
                return;
            }
            event_loop.set_control_flow(ControlFlow::Wait);
            self.app.with_renderer(|renderer| renderer.ios_pause_rendering());
            self.app.suspended(event_loop);
            log::info!("NCLR: iOS drawing paused");
        }

        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            let was_inactive = self.pause.leave();
            if ios_launcher::sleeping() {
                event_loop.set_control_flow(ControlFlow::Wait);
                return;
            }
            if was_inactive {
                self.app.with_renderer(|renderer| renderer.ios_resume_rendering());
                // Time spent inactive is not a camera or upload-pacing step.
                self.app.reset_frame_clock();
                event_loop.set_control_flow(ControlFlow::Poll);
                log::info!("NCLR: iOS drawing resumed, refreshing frame resources");
            }
            self.app.resumed(event_loop);
        }

        fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
            if matches!(event, WindowEvent::Occluded(true)) {
                self.suspended(event_loop);
            }
            // Winit sends focus loss/gain when UIKit swaps key windows.
            // Preserve those to release held keys and reset touch ownership.
            if !ios_launcher::playing() && !matches!(event, WindowEvent::Focused(_)) {
                return;
            }
            if !self.pause.blocks(&event) {
                self.app.window_event(event_loop, id, event);
            }
        }

        fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
            // Finish the current loader without handing off to a new world.
            if !self.pause.inactive && ios_launcher::returning() && self.app.draining_loader() {
                event_loop.set_control_flow(ControlFlow::WaitUntil(
                    Instant::now() + std::time::Duration::from_millis(16),
                ));
                return;
            }
            if self.pause.inactive
                || ios_launcher::wait_in_launcher(&mut Session(self.app, event_loop))
            {
                event_loop.set_control_flow(ControlFlow::Wait);
            } else {
                self.app.about_to_wait(event_loop);
            }
        }

        fn device_event(&mut self, event_loop: &ActiveEventLoop, id: DeviceId, event: DeviceEvent) {
            if ios_launcher::playing() {
                self.app.device_event(event_loop, id, event);
            }
        }

        fn memory_warning(&mut self, event_loop: &ActiveEventLoop) {
            self.app.memory_warning(event_loop);
        }

        fn exiting(&mut self, event_loop: &ActiveEventLoop) {
            self.app.exiting(event_loop);
        }
    }
}

impl WindowTarget<'_, '_> {
    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        // In play the on-screen joystick, buttons and look area own the
        // fingers. Everywhere else a finger is a click for the menus.
        if let WindowEvent::Touch(touch) = &event {
            if matches!(
                touch.phase,
                winit::event::TouchPhase::Started
                    | winit::event::TouchPhase::Ended
                    | winit::event::TouchPhase::Cancelled
            ) {
                log::info!(
                    "Horizon: iOS touch {:?} id {} at {:.1},{:.1}",
                    touch.phase,
                    touch.id,
                    touch.location.x,
                    touch.location.y
                );
            }
            if let WindowTarget::Loading(loading) = self
                && loading.menu_preview_contact(touch)
            {
                return;
            }
            if let WindowTarget::Ready(game) = self {
                // Through the app: a registered handler (splitscreen's `Split`) hosts
                // P1's game, whose own touch routing is the one below.
                let host = game.game();
                #[cfg(target_os = "ios")]
                if host.ios_touch_hub_open() {
                    host.clear_native_touch_panel_input(event_loop);
                    let size = host.renderer.as_ref().map_or([1, 1], |renderer| {
                        [renderer.config.width, renderer.config.height]
                    });
                    let offset = host.window.as_ref().map_or((0.0, 0.0), |window| {
                        let outer = window.outer_size();
                        (
                            ((outer.width as f64 - size[0] as f64) / 2.0).max(0.0),
                            ((outer.height as f64 - size[1] as f64) / 2.0).max(0.0),
                        )
                    });
                    host.touch_hub_event_raw(&event, offset);
                    return;
                }
                #[cfg(target_os = "ios")]
                host.track_ios_touch(event_loop, touch);
                // Resolve a saved world button before virtual cursor gestures,
                // menu overlays or touch_as_mouse can turn it into a left click.
                if host.screen == Screen::Options && host.ui.options.keybinds_touch_preview() {
                    let size = host.renderer.as_ref().map_or([1, 1], |renderer| {
                        [renderer.config.width, renderer.config.height]
                    });
                    let origin = host.world_keyboard_safe_origin();
                    if let Some(events) = host.ui.options.preview_contact(
                        &mut host.settings, &host.touch, touch, host.window.as_deref(), size, origin,
                    ) {
                        if let Err(error) = host.handle_option_events(events) {
                            log::error!("Could not apply touch binding: {error}");
                        }
                        return;
                    }
                }
                #[cfg(target_os = "ios")]
                if let Some(keys) = host.touch_switcher_keys() {
                    host.switcher_touch(event_loop, touch, keys);
                    return;
                }
                #[cfg(target_os = "ios")]
                if host.ios_menu_pointer_owns(touch.id as u64) {
                    let size = host
                        .renderer
                        .as_ref()
                        .map_or([1, 1], |r| [r.config.width, r.config.height]);
                    let offset = host.window.as_ref().map_or((0.0, 0.0), |w| {
                        let outer = w.outer_size();
                        (
                            ((outer.width as f64 - size[0] as f64) / 2.0).max(0.0),
                            ((outer.height as f64 - size[1] as f64) / 2.0).max(0.0),
                        )
                    });
                    host.route_ios_menu_pointer(event_loop, touch, offset);
                    return;
                }
                if (host.gui_takes_touch()
                    || (touch.phase != winit::event::TouchPhase::Started
                        && host.touch.touchpad_contact_was_reset(touch.id as u64)))
                    && host.menu_mouse_touch != Some(touch.id as u64)
                    && host.route_touchpad_event(event_loop, touch)
                {
                    return;
                }
                if host.menu_escape_touch == Some(touch.id as u64) {
                    if matches!(
                        touch.phase,
                        winit::event::TouchPhase::Ended | winit::event::TouchPhase::Cancelled
                    ) {
                        host.menu_escape_touch = None;
                    }
                    if touch.phase != winit::event::TouchPhase::Started {
                        return;
                    }
                    host.menu_escape_touch = None;
                }
                if touch.phase == winit::event::TouchPhase::Started
                    && host.screen == Screen::Playing
                    && host.title.is_none()
                    && !host.touch.has_touchpad()
                {
                    let size = host
                        .renderer
                        .as_ref()
                        .map_or([1, 1], |r| [r.config.width, r.config.height]);
                    host.touch.viewport(size[0].max(1), size[1].max(1));
                    let gui = horizon_client_render::hud::HudBatch::new(
                        size,
                        host.settings.gui_scale_inputs(),
                    );
                    #[cfg(target_os = "ios")]
                    let [u, v] = horizon_client_render::touch::ios_button_point(touch, host.window.as_deref(), size);
                    #[cfg(target_os = "ios")]
                    let (x, y) = (u * gui.width, v * gui.height);
                    #[cfg(not(target_os = "ios"))]
                    let x = (touch.location.x / f64::from(size[0].max(1))) as f32 * gui.width;
                    #[cfg(not(target_os = "ios"))]
                    let y = (touch.location.y / f64::from(size[1].max(1))) as f32 * gui.height;
                    if let Some([kx, ky, kw, kh]) = host.keyboard_button_rect(gui.width, gui.height)
                        && x >= kx
                        && x < kx + kw
                        && y >= ky
                        && y < ky + kh
                    {
                        host.menu_escape_touch = Some(touch.id as u64);
                        host.toggle_keyboard_input();
                        return;
                    }
                }
                if !host.gui_takes_touch() && host.menu_mouse_touch != Some(touch.id as u64) {
                    host.prepare_pixel_touch();
                    if touch.phase == winit::event::TouchPhase::Cancelled {
                        host.clear_pixel_touch();
                    }
                    host.touch_event(event_loop, touch);
                    host.capture_pixel_touch_tap();
                    return;
                }
            }
        }
        // Menus hit-test in the renderer surface. The touch is in the full
        // screen, so remove the safe-area inset before handing it over.
        let offset = match self {
            WindowTarget::Ready(game) => {
                let host = game.game();
                let size = host
                    .renderer
                    .as_ref()
                    .map_or([1, 1], |r| [r.config.width, r.config.height]);
                host.window.as_ref().map_or((0.0, 0.0), |w| {
                    let outer = w.outer_size();
                    (
                        ((outer.width as f64 - size[0] as f64) / 2.0).max(0.0),
                        ((outer.height as f64 - size[1] as f64) / 2.0).max(0.0),
                    )
                })
            }
            WindowTarget::Loading(loading) => {
                let size = loading
                    .renderer
                    .as_ref()
                    .map_or([1, 1], |r| [r.config.width, r.config.height]);
                loading.window.as_ref().map_or((0.0, 0.0), |w| {
                    let outer = w.outer_size();
                    (
                        ((outer.width as f64 - size[0] as f64) / 2.0).max(0.0),
                        ((outer.height as f64 - size[1] as f64) / 2.0).max(0.0),
                    )
                })
            }
        };
        #[cfg(target_os = "ios")]
        if let WindowTarget::Ready(game) = self
            && game.game().touch_hub_event_raw(&event, offset)
        {
            return;
        }
        // The shell's floating touch panel is iOS-only; elsewhere no panel takes touches.
        #[cfg(target_os = "ios")]
        let touch_hub_open = if let WindowTarget::Ready(game) = self {
            game.game().ios_touch_hub_open()
        } else {
            false
        };
        #[cfg(not(target_os = "ios"))]
        let touch_hub_open = false;
        // A touch menu button's synthetic mouse click routes through the app, as the
        // old `Split` handler call did; its events are sent once the host borrow ends.
        let mut synthetic: Vec<WindowEvent> = Vec::new();
        let mut handled = false;
        if let WindowTarget::Ready(game) = self {
            let host = game.game();
            if let WindowEvent::Touch(touch) = &event
                && !touch_hub_open
                && host.gui_takes_touch()
                && host.touchpad_menu_context().is_none()
                && touch.phase == winit::event::TouchPhase::Started
            {
                let size = host
                    .renderer
                    .as_ref()
                    .map_or([1, 1], |r| [r.config.width, r.config.height]);
                let gui = horizon_client_render::hud::HudBatch::new(
                    size,
                    host.settings.gui_scale_inputs(),
                );
                #[cfg(target_os = "ios")]
                let [u, v] = horizon_client_render::touch::ios_button_point(touch, host.window.as_deref(), size);
                #[cfg(target_os = "ios")]
                let (x, y) = (u * gui.width, v * gui.height);
                #[cfg(not(target_os = "ios"))]
                let x =
                    ((touch.location.x - offset.0) / f64::from(size[0].max(1))) as f32 * gui.width;
                #[cfg(not(target_os = "ios"))]
                let y =
                    ((touch.location.y - offset.1) / f64::from(size[1].max(1))) as f32 * gui.height;
                let menu_screen = match host.screen {
                    Screen::Inventory | Screen::Creative => Some(0),
                    Screen::Paused => Some(1),
                    _ => None,
                };
                if let Some(menu_screen) = menu_screen
                    && !host.default_touch_ui_hidden()
                {
                    host.touch.viewport(size[0].max(1), size[1].max(1));
                    let point = [x / gui.width.max(1.0), y / gui.height.max(1.0)];
                    if let Some(index) = host.touch.menu_button_at(menu_screen, point) {
                        let label = host
                            .touch
                            .menu_button_label(index)
                            .map(|label| label.to_owned());
                        if let Some(label) = label {
                            host.menu_escape_touch = Some(touch.id as u64);
                            let button = match label.as_str() {
                                "MouseLeft" => Some(winit::event::MouseButton::Left),
                                "MouseRight" => Some(winit::event::MouseButton::Right),
                                "MouseMiddle" => Some(winit::event::MouseButton::Middle),
                                _ => None,
                            };
                            if let Some(button) = button {
                                let device_id = winit::event::DeviceId::dummy();
                                for state in [
                                    winit::event::ElementState::Pressed,
                                    winit::event::ElementState::Released,
                                ] {
                                    synthetic.push(WindowEvent::MouseInput {
                                        device_id: device_id.clone(),
                                        state,
                                        button,
                                    });
                                }
                            } else {
                                host.deliver_menu_label(&label);
                            }
                            handled = true;
                        }
                    }
                }
                // Give the Key Binds toggle priority over saved menu hitboxes.
                let preview_toggle = host.screen == Screen::Options
                    && host.ui.options.keybinds_preview_hit((x, y));
                if !handled && !preview_toggle && !host.default_touch_ui_hidden() {
                    if let Some([kx, ky, kw, kh]) =
                        host.keyboard_button_rect(gui.width, gui.height)
                    {
                        if x >= kx && x < kx + kw && y >= ky && y < ky + kh {
                            host.menu_escape_touch = Some(touch.id as u64);
                            host.toggle_keyboard_input();
                            handled = true;
                        }
                    }
                }
                // World keymap overlays are drawn only on an open game screen.
                // Their saved hitboxes must not intercept the title menu.
                if !handled
                    && !preview_toggle
                    && host.title.is_none()
                    && host.screen != Screen::Playing
                    && !host.default_touch_ui_hidden()
                    && host.touchpad_menu_context()
                        != Some(horizon_client_render::touch::touchpad::Context::Chat)
                {
                    let menu_inventory =
                        matches!(host.screen, Screen::Inventory | Screen::Creative);
                    let [left, top, width, height] = host.touch.settings.menu_escape_rect(
                        menu_inventory,
                        gui.width,
                        gui.height,
                    );
                    if x >= left && x < left + width && y >= top && y < top + height {
                        host.menu_escape_touch = Some(touch.id as u64);
                        let _ = host.key_pressed(KeyCode::Escape, KeyCode::Escape);
                        handled = true;
                    }
                }
            }
        }
        if !synthetic.is_empty() {
            if let WindowTarget::Ready(game) = self {
                for event in synthetic {
                    game.window_event(event_loop, id, event);
                }
            }
            return;
        }
        if handled {
            return;
        }
        #[cfg(target_os = "ios")]
        if let WindowEvent::Touch(touch) = &event
            && let WindowTarget::Ready(game) = self
            && game.game().route_ios_menu_pointer(event_loop, touch, offset)
        {
            return;
        }
        if matches!(&event, WindowEvent::Touch(_))
            && let WindowTarget::Ready(game) = self
        {
            let host = game.game();
            if host.default_touch_ui_hidden() && host.menu_mouse_touch.is_none() {
                return;
            }
        }
        #[cfg(target_os = "ios")]
        if let WindowEvent::Touch(touch) = &event
            && let WindowTarget::Ready(game) = self
        {
            let host = game.game();
            let menu = host.gui_takes_touch();
            if host.pixel_inventory_touch(touch, offset) {
                return;
            }
            if !route_menu_mouse_touch(
                &mut host.menu_mouse_touch,
                touch.id as u64,
                touch.phase,
                menu,
            ) {
                return;
            }
        }
        if let Some(events) = touch_as_mouse(&event, offset) {
            for event in events {
                self.window_event(event_loop, id, event);
            }
            return;
        }
        match self {
            WindowTarget::Loading(loading) => loading.window_event(event_loop, id, event),
            WindowTarget::Ready(game) => game.window_event(event_loop, id, event),
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        match self {
            App::Loading(loading) => loading.resumed(event_loop),
            App::Ready(game) => game.with_dependent_mut(|_, app| app.resumed(event_loop)),
            App::Dormant(_) => {}
        }
    }
    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        match self {
            App::Dormant(_) => {}
            App::Loading(l) => WindowTarget::Loading(l).window_event(event_loop, id, event),
            App::Ready(g) => g.with_dependent_mut(|_, app| {
                WindowTarget::Ready(app).window_event(event_loop, id, event);
            }),
        }
    }
    fn device_event(&mut self, event_loop: &ActiveEventLoop, id: DeviceId, event: DeviceEvent) {
        if let App::Ready(game) = self {
            game.with_dependent_mut(|_, app| app.device_event(event_loop, id, event));
        }
    }
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        enum Step {
            Waiting,
            Ready(OwnedGame),
            Done,
            Failed(Box<dyn std::error::Error>),
        }
        let step = match self {
            App::Dormant(_) => return,
            App::Ready(game) => {
                #[cfg(target_os = "ios")]
                horizon_threads::ios_memory::poll(false);
                game.with_dependent_mut(|_, app| app.about_to_wait(event_loop));
                return;
            }
            App::Loading(loading) => {
                loading.about_to_wait(event_loop);
                #[cfg(target_os = "ios")]
                if loading.error.is_some() || matches!(loading.loaded, Some(Err(_))) {
                    crate::entry::ios_report_boot_stage(11);
                }
                if loading.error.is_some() {
                    event_loop.exit();
                    return;
                }
                if cfg!(target_os = "ios")
                    && loading.ui_at.is_some()
                    && matches!(loading.loaded, Some(Err(_)))
                {
                    return;
                }
                match if loading.menu.reload_packs
                    || !loading.ready_for_handoff()
                    || !loading.world_resources_done()
                {
                    None
                } else {
                    loading.loaded.take()
                } {
                    None => Step::Waiting,
                    Some(Err(e)) => Step::Failed(e.into()),
                    Some(Ok(loaded)) => match OwnedGame::try_new(loaded.resources.clone(), |res| {
                        loading.finish(res, loaded).map_err(Some)?.ok_or(None)
                    }) {
                        Ok(game) => Step::Ready(game),
                        Err(None) => Step::Done,
                        Err(Some(e)) => Step::Failed(e),
                    },
                }
            }
        };
        match step {
            Step::Waiting => {}
            Step::Ready(game) => {
                #[cfg(target_os = "ios")]
                crate::entry::ios_report_boot_stage(11);
                *self = App::Ready(game);
            }
            Step::Done => event_loop.exit(),
            Step::Failed(e) => {
                if let App::Loading(loading) = self {
                    loading.error = Some(e);
                }
                event_loop.exit();
            }
        }
    }
    fn exiting(&mut self, event_loop: &ActiveEventLoop) {
        if let App::Ready(game) = self {
            game.with_dependent_mut(|_, app| app.exiting(event_loop));
        }
    }
    fn memory_warning(&mut self, _event_loop: &ActiveEventLoop) {
        // iOS sends this before it kills a process for memory pressure. On
        // iOS the system heap's `release` empties its free pages, which can
        // bring the footprint back below the limit without touching live
        // data; log it so a report that ends here says a warning arrived.
        #[cfg(target_os = "ios")]
        horizon_threads::ios_memory::poll(true);
        log::warn!("Horizon: memory warning; releasing free heap pages");
        horizon_threads::release_everywhere();
    }
}

/// Every launch reads the prepared game files (`horizon-prepare`'s output, whose
/// manifest is `horizon-resources.json`): without them, say where they were
/// looked for and how to get them, before a window or a loader starts. `get` is
/// the page a hook sends the player to (`horizon_hooks::engine::get_the_game`).
pub(super) fn missing_resources(
    root: &std::path::Path,
    get: Option<horizon_hooks::GetTheGame>,
) -> Option<String> {
    let shown = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
    if !root.join("horizon-resources.json").is_file() {
        let launcher = get.map_or(String::new(), |get| {
            format!(
                "NCLR is started from its launcher: download it at {} (Download). It needs \
                 your own Minecraft: Java Edition; the launcher signs you in and prepares the \
                 game files.\nDevelopers: ",
                get.address
            )
        });
        return Some(format!(
            "NCLR's prepared game files are missing: no horizon-resources.json in {}\n\
             {launcher}horizon-prepare --prepare, or pass --resources <folder>",
            shown.display(),
        ));
    }
    damaged_prepared(root).map(|problem| {
        format!(
            "NCLR's prepared game files are damaged: {problem} in {}\n\
             Prepare them again with the launcher, or: horizon-prepare --prepare",
            shown.display()
        )
    })
}

/// Which top-level prepared file a killed preparation or an interrupted copy
/// left unusable. The loader parses these before it can start; naming one
/// beats serde's bare "expected value at line 1 column 1".
pub(super) fn damaged_prepared(root: &std::path::Path) -> Option<String> {
    let manifest = root.join("horizon-resources.json");
    let bytes = std::fs::read(&manifest).ok()?;
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Some("horizon-resources.json is empty".into());
    }
    if serde_json::from_slice::<serde_json::Value>(&bytes).is_err() {
        return Some("horizon-resources.json is not valid JSON".into());
    }
    for entry in std::fs::read_dir(root).ok()?.flatten() {
        let path = entry.path();
        if path.extension() != Some(std::ffi::OsStr::new("json")) {
            continue;
        }
        if std::fs::metadata(&path).is_ok_and(|meta| meta.len() == 0) {
            return Some(format!("{} is empty", entry.file_name().to_string_lossy()));
        }
    }
    None
}

/// `Minecraft.<init>`: `startedCleanly` left false means the previous start
/// died before `onGameLoadFinished`. Vanilla then leaves fullscreen
/// ("resetting fullscreen mode") so a start that died on the display mode can
/// come back; the resource packs are rolled back only when their load fails
/// (`rollbackResourcePacks`), not here. True when the last start was unclean.
pub(super) fn unclean_start_recovery(settings: &mut Settings) -> bool {
    // Vanilla's field defaults true: only an explicit `false` is an unclean
    // start; an options file that never had the key is not one.
    let unclean = matches!(
        settings.file.get("startedCleanly"),
        Some(horizon_client::options_file::V::Bool(false))
    );
    if unclean {
        settings.fullscreen = false;
        settings.file.fullscreen_resolution = None;
        settings.horizon.msaa4x = false;
    }
    unclean
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unclean_start_recovery_resets_msaa4x() {
        let mut settings = Settings::default();
        settings.horizon.msaa4x = true;
        // Clean start leaves msaa4x untouched.
        assert!(!unclean_start_recovery(&mut settings));
        assert!(settings.horizon.msaa4x);

        // Unclean start resets msaa4x to false.
        settings.file.set(
            "startedCleanly",
            horizon_client::options_file::V::Bool(false),
        );
        assert!(unclean_start_recovery(&mut settings));
        assert!(!settings.horizon.msaa4x);
    }
}
