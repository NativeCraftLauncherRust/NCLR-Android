//! The mouse in play: the look it turns, the pointer grab (`MouseHandler.grabMouse` /
//! `releaseMouse`), the cursor icon, and pausing a world whose window loses focus.
use super::*;
use horizon_client_render::touch::touchpad::{
    Context as TouchpadContext, Edge as TouchpadEdge, Input as TouchpadInput,
};
#[cfg(target_os = "linux")]
use winit::platform::wayland::WindowExtWayland;

fn studio_suppresses_focus_pause(replay_active: bool, freecam_active: bool) -> bool {
    replay_active || freecam_active
}

impl Game<'_> {
    pub(super) fn keyboard_mouse_mode(&self) -> bool {
        self.ios_keyboard_mouse_mode
    }

    pub(super) fn default_touch_ui_hidden(&self) -> bool {
        // A connected keyboard or mouse is the player's input: the on-screen
        // controls go, whatever the launcher's controller is. The keypad used
        // to stay drawn in this mode, so a keyboard next to it left a whole
        // keyboard's worth of keys on the screen. The touchpad's own buttons
        // keep their per-button "show in keyboard/mouse mode" opt-in.
        self.keyboard_mouse_mode()
    }

    pub(super) fn gamepad_hides_touch(&self) -> bool {
        self.ios_gamepad_active && self.settings.controller.hide_touch_controls
    }

    #[cfg(target_os = "ios")]
    pub(super) fn set_ios_keyboard_mouse_mode(
        &mut self,
        event_loop: &dyn EventLoopCtl,
        active: bool,
    ) {
        if self.ios_keyboard_mouse_mode == active {
            return;
        }
        if active {
            self.yield_ios_gamepad(event_loop);
        }
        self.ios_keyboard_mouse_mode = active;
        self.touch.set_touchpad_hardware_mode(active);
        if self.default_touch_ui_hidden() {
            self.touch.clear();
            self.clear_pixel_touch();
            self.pixel_inventory = None;
            self.pad.inject_state(Default::default());
            self.reset_touchpad_context(event_loop, None);
        }
        log::info!("Horizon: iOS touch keyboard/mouse mode active={active}");
    }

    /// Horizon PE, iOS: a window event that only a real device makes says the
    /// player is on the keyboard or mouse. A keyboard's key does, unless the
    /// system keyboard is up (that key is the IME's, not the player's); a
    /// pointer move, button or wheel does, when a mouse is attached. Nothing
    /// else does: a phone's synthesized events cannot switch the mode.
    #[cfg(target_os = "ios")]
    pub(super) fn ios_input(&mut self, event_loop: &dyn EventLoopCtl, event: &WindowEvent) {
        use winit::event::WindowEvent;
        // Menu navigation synthesizes mouse events. They cannot take
        // the controller back from the player who just generated them.
        if self.pad_synthetic_input() {
            return;
        }
        let keyboard_mouse = match event {
            WindowEvent::KeyboardInput {
                is_synthetic: false, ..
            } => !self.ime_allowed && crate::entry::ios_hardware_keyboard(),
            // Only a pointer that is there: nothing else makes these on a phone.
            WindowEvent::CursorMoved { .. }
            | WindowEvent::MouseInput { .. }
            | WindowEvent::MouseWheel { .. } => crate::entry::ios_hardware_mouse(),
            _ => false,
        };
        if keyboard_mouse {
            self.set_ios_keyboard_mouse_mode(event_loop, true);
        }
    }

    /// Horizon PE, iOS: a mouse moved or clicked. On an iPhone that is all a
    /// mouse says until the window holds it (there is no pointer to move over
    /// the window), and the player using it makes it the input; while playing,
    /// the window takes it as it would have when the world opened.
    #[cfg(target_os = "ios")]
    pub(super) fn ios_mouse_used(
        &mut self,
        event_loop: &dyn EventLoopCtl,
        event: &winit::event::DeviceEvent,
    ) {
        use winit::event::DeviceEvent;
        let used = match event {
            DeviceEvent::MouseMotion { delta: (x, y) } => *x != 0.0 || *y != 0.0,
            DeviceEvent::Button { .. } => true,
            _ => false,
        };
        if !used || !crate::entry::ios_hardware_mouse() {
            return;
        }
        self.set_ios_keyboard_mouse_mode(event_loop, true);
        if !self.captured
            && self.title.is_none()
            && self.screen == Screen::Playing
            && !self.screen_over_playing()
            && self.player.is_some()
        {
            self.capture(true);
        }
    }

    #[cfg(target_os = "ios")]
    pub(super) fn track_ios_touch(
        &mut self,
        event_loop: &dyn EventLoopCtl,
        touch: &winit::event::Touch,
    ) {
        use winit::event::TouchPhase;
        match touch.phase {
            TouchPhase::Started => {
                self.yield_ios_gamepad(event_loop);
                self.ios_direct_touches.insert(touch.id as u64);
                // A finger's release can be lost across a screen change, a
                // system gesture or the touch bridge being reinstalled. A
                // menu-mouse owner left behind then drops every later menu
                // touch (`route_menu_mouse_touch`), so the title and the pause
                // menu stop answering. Clear it once its own finger is up.
                if let Some(owner) = self.menu_mouse_touch
                    && owner != touch.id as u64
                    && !self.ios_direct_touches.contains(&owner)
                {
                    log::info!("Horizon: iOS dropped a stale menu-mouse owner {owner}");
                    self.menu_mouse_touch = None;
                }
                crate::entry::note_ios_touch_input();
                self.set_ios_keyboard_mouse_mode(event_loop, false);
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                if self.ios_direct_touches.remove(&(touch.id as u64)) {
                    crate::entry::note_ios_touch_input();
                }
            }
            TouchPhase::Moved => {}
        }
    }

    /// Whether a GUI owns touches: a screen, the title, a dialog, the sign
    /// editor or a server prompt. Only a bare world uses the on-screen
    /// controls; everywhere else a finger has to click like a mouse, or the
    /// overlay's buttons cannot be pressed.
    pub(super) fn gui_takes_touch(&self) -> bool {
        #[cfg(target_os = "ios")]
        if crate::entry::ios_touch_hub_open() {
            return true;
        }
        self.screen != Screen::Playing
            || self.title.is_some()
            || self.sign_edit.is_some()
            || self.remote_loading()
            || self.dialog_open()
            || self.command_prompt.is_some()
            || self.link_prompt.is_some()
            || self.code_of_conduct.is_some()
            || self.book.is_some()
    }

    /// The persistent on-screen keyboard button, in the frame's GUI pixels.
    /// Its saved `keyboard` placement comes from the launcher's touch editor.
    pub(crate) fn keyboard_button_rect(&self, width: f32, height: f32) -> Option<[f32; 4]> {
        use horizon_client_render::touch::Control;
        // Hide the live keyboard and its hit target together during the preview.
        if self.screen == Screen::Options && self.ui.options.keybinds_touch_preview() {
            return None;
        }
        // The title's keyboard button must remain reachable regardless of a
        // saved world layout. Legacy keymaps can place it over the menu itself.
        if self.gamepad_hides_touch() {
            return None;
        }
        if self.title.is_some() {
            let placement = horizon_client_render::touch::Settings::default()
                .placement(Control::Keyboard);
            let [x, y, w, h] = placement.rect(width / height.max(1.0));
            return Some([x * width, y * height, w * width, h * height]);
        }
        if self.touchpad_menu_context().is_some()
            || self.touch.has_touchpad() && self.ui.hide_gui && !self.gui_takes_touch()
            || self.default_touch_ui_hidden()
                && (!self.touch.has_touchpad()
                    || self.gui_takes_touch()
                    || !self.touch.show_world_touch_control(Control::Keyboard))
        {
            return None;
        }
        let safe_origin = (self.touch.has_touchpad() && !self.gui_takes_touch())
            .then(|| self.world_keyboard_safe_origin());
        Some(self.touch.keyboard_rect(width, height, safe_origin))
    }

    pub(super) fn load_touch_controls() -> horizon_client_render::touch::TouchControls {
        use horizon_client_render::touch::{TouchControls, touchpad::CONTROLLER_ENV};
        let home = std::env::var_os("HORIZON_HOME").map(std::path::PathBuf::from);
        let selection = std::env::var(CONTROLLER_ENV).ok();
        TouchControls::load_ios_controller(home.as_deref(), selection.as_deref())
    }

    pub(super) fn world_keyboard_safe_origin(&self) -> [f32; 2] {
        Self::keyboard_safe_origin(self.window.as_deref())
    }

    pub(super) fn keyboard_safe_origin(_window: Option<&winit::window::Window>) -> [f32; 2] {
        #[cfg(target_os = "ios")]
        if let Some(window) = _window
            && let (Ok(inner), Ok(outer)) = (window.inner_position(), window.outer_position())
        {
            // The iOS winit port reports the safe origin and the full drawable
            // origin in physical pixels in the same screen coordinate space.
            let size = window.inner_size();
            return [
                (inner.x - outer.x).max(0) as f32 / size.width.max(1) as f32,
                (inner.y - outer.y).max(0) as f32 / size.height.max(1) as f32,
            ];
        }
        [0.0; 2]
    }

    /// The options `MouseHandler.turnPlayer` reads.
    pub(super) fn look_options(&self) -> LookOptions {
        LookOptions {
            sensitivity: f64::from(self.settings.sensitivity),
            smooth_camera: self.smooth_camera,
            scoping: self.camera_type.is_first_person() && self.scoping(),
            invert_x: self.settings.invert_x,
            invert_y: self.settings.invert_y,
            // Horizon's polar spyglass look: the option's own policy lives in
            // `spyglass_polar_look`, its own module of the Horizon layer, and is read here, at
            // the call, so the engine's mouse only gets the plain scale. `cfg!` is the house
            // gate for Horizon code (`docs/forking.md`), read beside the option it wraps. A
            // studio freecam turns its own camera before the scale means anything, and the
            // pitch here is the player's, not the freecam's.
            yaw_scale: crate::spyglass_polar_look::yaw_scale(
                self.pitch,
                cfg!(feature = "horizon-extras")
                    && self.settings.extras.spyglass_polar_look
                    && !self.studio.flying(),
            ),
        }
    }
    /// `MouseHandler.handleAccumulatedMovement` and `Entity.turn`, once per frame.
    /// An agent moving the mouse (`mouse-move`) counts as a grabbed pointer in
    /// an active window, as it cannot grab the real one.
    pub(super) fn apply_mouse_look(&mut self) {
        let mut look = self.look_options();
        let time = self.started.elapsed().as_secs_f64();
        let pointer = self.captured
            || self.agent_pointer
            || (cfg!(target_os = "ios") && crate::entry::ios_virtual_mouse());
        let grabbed = pointer
            && self.screen == Screen::Playing
            && (self.player.is_some() || self.studio.flying());
        // iOS's one game window can be visible and receiving input before
        // UIKit reports it as key (17/18), and the shell's mouse/virtual-mouse
        // path already delivered the motion; don't drop it on the focus flag.
        let active = self.focused || self.agent_pointer || cfg!(target_os = "ios");
        if active
            && grabbed
            && mod_api::__private::listened(mod_api::HookId::CalculatePlayerTurn)
            && let Some(remote) = &self.remote
        {
            self.native_calculate_player_turn(
                self.own_entity_id(),
                remote.profile,
                &mut look.sensitivity,
                &mut look.smooth_camera,
            );
        }
        if let Some((xo, yo)) = self
            .mouse
            .handle_accumulated_movement(time, active, grabbed, look)
        {
            self.look_turn(xo, yo);
        }
    }
    /// A look from any device, in `Entity.turn` units: the tutorial's "look
    /// around" step hears it and Horizon's zoom slows it, for the mouse and a
    /// controller alike.
    /// The touch look's damping while the use button is held (`lookDamping`):
    /// the same drag steadies the aim instead of swinging it.
    fn touch_look_damping(&self) -> f64 {
        if self
            .touch
            .touchpad_input_held(horizon_client_render::touch::touchpad::Input::Builtin(
                horizon_client_render::touch::Control::Use,
            ))
        {
            f64::from(self.touch.settings.look_damping)
        } else {
            1.0
        }
    }

    pub(super) fn look_turn(&mut self, x: f64, y: f64) {
        self.tutorial.mouse(x, y);
        let zoom = self.zoom_turn_scale();
        self.turn_player(x * zoom, y * zoom);
    }
    /// One finger on the on-screen controls: the joystick and buttons feed the
    /// virtual pad; a drag on the world turns the camera.
    pub(super) fn touch_event(&mut self, event_loop: &dyn EventLoopCtl, touch: &winit::event::Touch) {
        // The renderer, the HUD and the touch controls all use the surface
        // size. winit's `inner_size` is the safe area and is smaller than the
        // surface on a notched device, so it must not be used here.
        let [width, height] = self.renderer.as_ref().map_or_else(
            || {
                self.window.as_ref().map_or([1, 1], |w| {
                    let size = w.inner_size();
                    [size.width.max(1), size.height.max(1)]
                })
            },
            |r| [r.config.width.max(1), r.config.height.max(1)],
        );
        self.touch.viewport(width, height);
        #[cfg(target_os = "ios")]
        let point = horizon_client_render::touch::ios_button_point(
            touch, self.window.as_deref(), [width, height],
        ).map(|v| v.clamp(0.0, 1.0));
        #[cfg(not(target_os = "ios"))]
        let point = [
            (touch.location.x as f32 / width as f32).clamp(0.0, 1.0),
            (touch.location.y as f32 / height as f32).clamp(0.0, 1.0),
        ];
        // A mod's own controls see the finger first and may take it, so the two
        // never answer the same touch. They are told even when a hardware
        // keyboard or mouse hides the game's controls.
        let phase = match touch.phase {
            winit::event::TouchPhase::Started => 0,
            winit::event::TouchPhase::Moved => 1,
            winit::event::TouchPhase::Ended => 2,
            winit::event::TouchPhase::Cancelled => 3,
        };
        let mut canceled = false;
        self.native_touch_input(touch.id as u64, phase, point, [width, height], &mut canceled);
        if canceled {
            self.cancel_touchpad_contact(event_loop, touch.id as u64);
            self.cancel_pixel_hotbar(touch.id as u64);
            self.touch.ignore(touch.id as u64);
            return;
        }
        if self.route_touchpad_event(event_loop, touch) {
            return;
        }
        let started = touch.phase == winit::event::TouchPhase::Started;
        let ended = touch.phase == winit::event::TouchPhase::Ended;
        let hide_default = self.default_touch_ui_hidden();
        if hide_default {
            // Only the remaining controls may start a touch in keyboard/mouse mode.
            let on_control = if started {
                self.touch.control_at(point).is_some()
            } else {
                self.touch.owns_pointer(touch.id as u64)
            };
            if !self.touch.has_touchpad() || !on_control {
                return;
            }
        } else if self.pixel_hotbar_touch(touch, point, [width, height]) {
            return;
        }
        if touch.phase == winit::event::TouchPhase::Cancelled {
            self.touch.cancel(touch.id as u64);
            return;
        }
        // Tapping the hotbar picks its slot. Ask the HUD for its real GUI
        // geometry: the bar is 182x22 GUI pixels, centred at the bottom, so a
        // normalized strip is off by the GUI scale and the side margins.
        if started && !hide_default && !(self.touch.settings.experimental_pixel_touch && self.ui.hide_gui) {
            let gui = horizon_client_render::hud::HudBatch::new(
                [width, height],
                self.settings.gui_scale_inputs(),
            );
            let (gw, gh) = (gui.width as f32, gui.height as f32);
            let gx = point[0] * gw;
            let gy = point[1] * gh;
            let left = (gw - 182.0) / 2.0;
            if gy >= gh - 22.0 && gy <= gh && gx >= left && gx <= left + 182.0 {
                let slot = (((gx - left) / 20.0).floor() as usize).min(8);
                self.hotbar_presses.push((self.hotbar_seq, slot));
                self.hotbar_seq += 1;
                self.touch.ignore(touch.id as u64);
                return;
            }
        }
        let owned = self.touch.owns_pointer(touch.id as u64);
        let turns = self
            .touch
            .update(touch.id as u64, point, started, ended);
        if ended && !owned {
            // UIKit can pair a lost start with a later end after a system
            // gesture. Drop any latch it left behind instead of mining again.
            self.touch.clear();
        }
        // The shell's virtual-mouse drag owns a one-finger look: it sends
        // the motion itself, and turning here as well would be twice the
        // finger's travel. Multi-touch and non-drag touches keep this path.
        let virtual_mouse = cfg!(target_os = "ios") && crate::entry::ios_virtual_mouse();
        if turns != [0.0, 0.0] && !virtual_mouse {
            let degrees = horizon_client_render::touch::camera_delta(
                turns,
                width,
                height,
                &self.touch.settings,
            );
            // `Entity.turn` units: the mouse's accumulated delta is degrees / 0.15.
            let damping = self.touch_look_damping();
            self.look_turn(
                f64::from(degrees[0]) / 0.15 * damping,
                f64::from(degrees[1]) / 0.15 * damping,
            );
        }
    }
    pub(super) fn apply_touch_key_events(&mut self) -> bool {
        use horizon_client_input::held::Source;
        let mut attack_clicked = false;
        for (label, down) in self.touch.key_events() {
            // The keypad's labels are the launcher's aliases (`Alt`, `ArrowUp`,
            // `Esc`) and input kinds, so resolve them exactly as the keypad did
            // when it accepted the layout.
            let input = if label == "action:key.swapOffhand" {
                Some(TouchpadInput::Key(KeyCode::KeyF))
            } else {
                horizon_client_render::touch::touchpad::launcher_input(&label)
            };
            match input {
                Some(TouchpadInput::Mouse(button)) => {
                    let accepted = self.with_user_input(true, |game| {
                        game.touch_mouse_button_input(button, down)
                    });
                    if !accepted {
                        continue;
                    }
                    if button == winit::event::MouseButton::Left {
                        attack_clicked |= down;
                    } else {
                        let _ = self.mouse_mapping(button, down, Source::Pad);
                    }
                    self.with_user_input(true, |game| {
                        game.touch_mouse_button_post(button, down);
                    });
                }
                Some(TouchpadInput::Key(key)) => {
                    horizon_client_input::modifiers::set_key(
                        &mut self.touchpad_modifiers, &mut self.touchpad_modifier_keys, key, down,
                    );
                    if down && (!self.gui_takes_touch() || self.touch_switcher_keys().is_some())
                        && self.touchpad_debug_key(key)
                    {
                        self.with_user_input(true, |game| game.touch_key_input(key, down));
                        continue;
                    }
                    if !down && self.touchpad_debug_modifier == Some(key) {
                        self.touchpad_debug_modifier = None;
                        if !self.physical_keys.contains(&key) {
                            self.debug_key(key, horizon_client::debug_keys::KeyAction::Release);
                        }
                    }
                    if down && self.fabric_key_press(key) {
                        self.with_user_input(true, |game| game.touch_key_input(key, down));
                        continue;
                    }
                    if matches!(key, KeyCode::ShiftLeft | KeyCode::ControlLeft) {
                        let slot = usize::from(key == KeyCode::ControlLeft);
                        let action = if down { horizon_client_input::keymapping::KeyAction::Press }
                                     else { horizon_client_input::keymapping::KeyAction::Release };
                        let screen_open = self.screen != Screen::Playing || self.title.is_some();
                        self.toggles.key(slot, action, screen_open, false);
                        self.sync_toggle(slot);
                        if down {
                            let _ = self.key_pressed(key, key);
                        }
                    } else {
                        let _ = self.mapped_key(key, down, false, key, Source::Pad);
                    }
                    self.with_user_input(true, |game| game.touch_key_input(key, down));
                }
                _ => {}
            }
        }
        attack_clicked
    }

    /// A key added to the inventory or pause canvas, apart from the pointer
    /// buttons the caller delivers as mouse clicks. The keyboard control
    /// toggles the system keyboard; every other label is one press and
    /// release through the normal on-screen key path.
    pub(super) fn deliver_menu_label(&mut self, label: &str) {
        if matches!(label, "系统键盘" | "键盘" | "Keyboard") {
            self.toggle_keyboard_input();
            return;
        }
        self.touch.tap_label(label);
        let _ = self.apply_touch_key_events();
    }

    pub(super) fn apply_touch_attack(&mut self, held: bool, clicked: bool) {
        let was_held = std::mem::replace(&mut self.touch_attack_down, held);
        use horizon_client_input::held::Source;
        let button = winit::event::MouseButton::Left;
        // Touch already chooses between a held button and an explicit toggle.
        // A controller/keyboard toggle must not swallow the touch release.
        // The touch release clears its own latch even while a keyboard or
        // mouse is attached. Only a physical button that still holds the same
        // action keeps it down.
        if held {
            self.toggles.0[2].set_down(true, false);
            self.left = self.toggles.is_down(2);
        } else if !self.input_holds("key.attack")
            && !self.mouse_mapping_held_elsewhere(button, Source::Pad)
        {
            // Releasing is idempotent and must run even when the previous
            // frame already saw no attack. Otherwise a release that arrives
            // after a screen transition can leave left stuck down and mine
            // again as soon as the world resumes. force_up also drops a pad
            // toggle that set_down(false) cannot clear.
            self.toggles.0[2].force_up();
            self.left = self.toggles.is_down(2);
        }
        if (!was_held && held) || clicked {
            self.pvp_click(button);
            self.mouse_mapping_click(button);
        }
    }
    /// Acts on the one-shot touch buttons that are not pad buttons.
    pub(super) fn apply_touch_requests(&mut self) {
        use horizon_client::debug_keys::KeyAction;
        if std::mem::take(&mut self.touch.clicked) {
            self.audio.play_button_click();
        }
        if std::mem::take(&mut self.touch.debug_requested) {
            self.debug_key(KeyCode::F3, KeyAction::Press);
            self.debug_key(KeyCode::F3, KeyAction::Release);
        }
        if std::mem::take(&mut self.touch.perspective_requested) {
            let _ = self.key_pressed(KeyCode::F5, KeyCode::F5);
        }
        if std::mem::take(&mut self.touch.settings_requested) {
            let _ = self.key_pressed(KeyCode::F1, KeyCode::F1);
        }
        if self.touch.take_keyboard_request() {
            self.toggle_keyboard_input();
        }
        if std::mem::take(&mut self.touch.chat_requested) {
            self.open_chat_method("");
        }
    }

    /// The dedicated keyboard control: with a focused text field it toggles the
    /// system keyboard; with a screen open it toggles the keyboard for that
    /// screen without trying to replace it; in the bare world it opens chat and
    /// asks for the keyboard.
    pub(crate) fn toggle_keyboard_input(&mut self) {
        if self.text_field_focused() {
            let show = !self.ime_allowed;
            self.ime_hidden = !show;
            if let Some(window) = &self.window {
                window.set_ime_allowed(show);
            }
            self.ime_allowed = show;
            self.ime_area = None;
            if !show {
                horizon_client::preedit::reset();
            }
            return;
        }
        if self.gui_takes_touch() {
            // A screen or overlay can keep its text fields itself (a mod's own
            // screen does), so the engine may not see their focus. The keyboard
            // button opens the keyboard for it instead of replacing it with chat.
            let show = !self.ime_allowed;
            self.ime_hidden = false;
            self.ime_manual = show;
            if let Some(window) = &self.window {
                window.set_ime_allowed(show);
            }
            self.ime_allowed = show;
            self.ime_area = None;
            if !show {
                horizon_client::preedit::reset();
            }
            return;
        }
        self.open_chat_method("");
        self.ime_focus_was_active = true;
        self.ime_hidden = false;
        if let Some(window) = &self.window {
            window.set_ime_allowed(true);
        }
        self.ime_allowed = true;
        self.ime_area = None;
    }
    /// `Minecraft.pause`: a single-player game with a pausing screen open.
    pub(super) fn pauses_game(&self) -> bool {
        self.has_singleplayer_server()
            && !self.is_published()
            && !self.has_split_players()
            && self.title.is_none()
            && top_screen_pauses(
                // A dialog (and its warning or waiting screen) is the
                // screen Minecraft set, over whatever was open.
                self.dialog_open().then(|| self.dialogs.pauses_world()),
                self.book.as_ref().map(|book| book.pauses_world()),
                self.screen.is_pause_screen(),
                self.win_screen_pauses(),
            )
    }
    /// A screen open over gameplay while `screen` stays `Playing`: a book or
    /// lectern, a sign, a server dialog, the code of conduct, a link or
    /// server pack prompt (vanilla's `Minecraft.screen` is set for each).
    pub(super) fn screen_over_playing(&self) -> bool {
        self.book.is_some() || self.sign_edit.is_some() || self.prompt_open()
    }
    /// A prompt is up: over the world or over another open screen, it takes the input and is
    /// answered first, in the order of `handle_window_event`'s arms and of what draws on top.
    pub(super) fn prompt_open(&self) -> bool {
        self.dialog_open()
            || self.code_of_conduct.is_some()
            || self.link_prompt.is_some()
            || self.command_prompt.is_some()
            || self.server_packs.prompt.is_some()
    }
    /// `Minecraft.pauseIfInactive`: a window without focus for more than 500 ms
    /// pauses the game. An open screen (books, signs, the pack prompt, a server
    /// dialog) stays instead of pausing (`Gui.setPauseScreen`). So does the
    /// level loading screen, drawn over `Screen::Playing` while a world's
    /// terrain comes in: vanilla's `screen` is the `LevelLoadingScreen` then,
    /// not null (#19952).
    pub(super) fn pause_if_inactive(&mut self) {
        if self
            .focus_lost
            .is_some_and(|t| t.elapsed() > Duration::from_millis(500))
            && self.control.is_none()
            && self.screen == Screen::Playing
            && !self.remote_screen_up()
            && !studio_suppresses_focus_pause(self.replay.playing(), self.studio.flying())
            && self.player.is_some()
            && !self.options.no_pause
            && self.settings.file.bool("pauseOnLostFocus")
            && !self.pad_keeps_playing_unfocused()
            && self.book.is_none()
            && self.sign_edit.is_none()
            && self.server_packs.prompt.is_none()
            && !self.dialog_open()
        {
            self.pause_focus = None;
            self.set_screen(Screen::Paused);
        }
    }
    /// `KeyMapping.setAll`: every key physically held is held again, as the
    /// mapping it is bound to, so a key pressed or kept down behind a screen
    /// counts once the game has the keyboard back. A sneak or sprint that
    /// toggles keeps its toggle state (`shouldSetOnIngameFocus`).
    pub(in crate::game) fn restore_held_keys(&mut self) {
        let held: Vec<KeyCode> = self.physical_keys.iter().copied().collect();
        let toggles = [self.settings.toggle_crouch, self.settings.toggle_sprint];
        for key in held {
            for mapped in self.settings.keys.translate_all(key) {
                match mapped {
                    Ok(slot_key @ (KeyCode::ShiftLeft | KeyCode::ControlLeft)) => {
                        let slot = usize::from(slot_key == KeyCode::ControlLeft);
                        if !toggles[slot] {
                            self.toggles.0[slot].set_down(true, false);
                            self.sync_toggle(slot);
                        }
                    }
                    Ok(other) => {
                        self.keys.insert(other);
                    }
                    Err(_) => {}
                }
            }
        }
    }
    /// How much of winit's `DeviceEvent::MouseMotion` is the person's motion:
    /// on X11 a confined pointer grab delivers every raw device event twice,
    /// once as the grab owner and once as the root-window selection
    /// (rust-windowing/winit#2846, #3773), so half of the doubled stream is
    /// the motion. One with no grab, a locked one, or off X11.
    pub(super) fn device_motion_scale(&self) -> f64 {
        #[cfg(target_os = "linux")]
        let x11 = self
            .window
            .as_ref()
            .is_some_and(|window| window.xdg_toplevel().is_none());
        #[cfg(not(target_os = "linux"))]
        let x11 = false;
        confined_grab_motion_scale(self.capture_mode, x11)
    }
    /// `MouseHandler.grabMouse` / `releaseMouse`. Both put the pointer at
    /// the window's centre, so a screen opened from gameplay (inventory,
    /// chest, pause, chat, sign, book, death) starts with the cursor in the
    /// middle instead of wherever the system last left it. Releasing when
    /// already released does nothing, so moving from screen to screen keeps
    /// the cursor where it is. Like GLFW's `glfwSetCursorPos`, nothing warps
    /// while the window is unfocused (losing focus releases the pointer).
    pub(super) fn capture(&mut self, capture: bool) {
        self.capture_inner(capture, false);
    }
    fn capture_inner(&mut self, capture: bool, vanilla_grab: bool) {
        // A guest's action (`as_guest`) opens and closes screens on the
        // guest's own client: the window's pointer stays the host's (#687).
        if self.lan_acting.is_some() {
            return;
        }
        // MouseHandler.grabMouse never captures an inactive window, and vanilla
        // grabs only on `setScreen(null)`: the pack prompt and server dialogs
        // are screens over the world that keep the pointer. The title screen is
        // a screen too. `focused` starts true and only follows Focused events,
        // so a window that opened in the background (never focused, so never
        // told it lost the focus) is asked itself (`Minecraft.isWindowActive`).
        let guards = self.grab_guards(capture);
        if grab_refused(guards) {
            return;
        }
        // `mouse_grab_pre`: a mod keeps the pointer free when the game is
        // about to grab it, and a cancelled grab does nothing at all.
        if grab_hook_fires(
            capture,
            self.captured,
            self.keyboard_mouse,
            self.mouse_grab_hook_active,
        ) && self.window.is_some()
        {
            self.mouse_grab_hook_active = true;
            let mut canceled = false;
            self.native_mouse_grab_pre(&mut canceled);
            self.mouse_grab_hook_active = false;
            if canceled {
                return;
            }
        }
        // A veto cancels the whole grab. Once accepted, vanilla sets
        // missTime even if the OS later refuses to lock the pointer.
        if vanilla_grab
            && grab_sets_miss_time(
                guards,
                self.captured,
                self.keyboard_mouse,
                self.lan_acting.is_some(),
            )
        {
            self.clicks.miss_time = 10000;
        }
        // The container screen's press state belongs to the screen: a screen
        // that takes the pointer over starts with its own state, as
        // `AbstractContainerScreen` does, so a press whose release never
        // arrived (the pointer left the window) cannot wedge the next
        // screen's quick move and clicks.
        self.reset_inventory_clicks();
        if !capture {
            self.stop_mining();
            self.studio.rmb_down = false;
        }
        // The real pointer takes over from an agent's.
        self.agent_pointer = false;
        // Splitscreen: another player has the pointer; this one's menus leave it alone.
        if !self.keyboard_mouse {
            self.captured = false;
            self.capture_mode = None;
            return;
        }
        // A mod screen that grabs the pointer keeps the world's keys up.
        if capture && !self.captured && !cfg!(target_os = "macos") && self.screen != Screen::Mod {
            // MouseHandler.grabMouse: KeyMapping.setAll unless
            // InputQuirks.RESTORE_KEY_STATE_AFTER_MOUSE_GRAB is off (macOS).
            self.restore_held_keys();
        }
        let Some(window) = &self.window else { return };
        let size = self.renderer.as_ref().map_or_else(
            || window.inner_size().into(),
            |r| [r.config.width, r.config.height],
        );
        let [vx, vy] = self.view_at.map(f64::from);
        let centre = winit::dpi::PhysicalPosition::new(
            vx + f64::from(size[0]) / 2.0,
            vy + f64::from(size[1]) / 2.0,
        );
        let warp = |window: &Window| {
            let _ = window.set_cursor_position(centre);
        };
        let was_grabbed = self.captured;
        if self.internal_grab() {
            // Its grab is internal (an agent turns the view with `mouse-move`). A grab the
            // window already held when a scripted run began stays the system's until the
            // run ends (`settle_after_run`).
            if capture {
                self.mouse.set_ignore_first_move();
            }
            self.captured = capture;
        } else if capture {
            self.mouse.set_ignore_first_move();
            // macOS warps by re-associating the mouse with the pointer,
            // which undoes a Locked grab and leaves the pointer free: warp
            // first there. Wayland moves a pointer only while it is locked,
            // so everywhere else warp after grabbing (Windows does both).
            #[cfg(target_os = "macos")]
            warp(window);
            // Windows clips a Locked pointer to a 1x1 rectangle where it is, and `SetCursorPos`
            // stays inside that clip: warp first, or the pointer stays frozen wherever it was
            // (over another window, on another monitor) instead of the window's centre (#6076).
            #[cfg(windows)]
            if self.focused {
                warp(window);
            }
            self.capture_mode = if window.set_cursor_grab(CursorGrabMode::Locked).is_ok() {
                Some(CursorGrabMode::Locked)
            } else if window.set_cursor_grab(CursorGrabMode::Confined).is_ok() {
                Some(CursorGrabMode::Confined)
            } else {
                None
            };
            self.captured = self.capture_mode.is_some();
            // Windows already warped above, inside the clip's own position.
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            if self.captured && self.focused {
                warp(window);
            }
        } else {
            if self.captured {
                // Wayland moves a pointer only as the locked pointer's
                // position hint, which the compositor applies as the lock
                // goes (sway and Hyprland do): set it before ungrabbing.
                // X11, Windows and macOS warp, so warp again once free
                // (Wayland refuses that one).
                if self.focused {
                    warp(window);
                }
                let _ = window.set_cursor_grab(CursorGrabMode::None);
                if self.focused {
                    warp(window);
                }
            } else {
                let _ = window.set_cursor_grab(CursorGrabMode::None);
            }
            self.captured = false;
            self.capture_mode = None;
        }
        // MouseHandler.grabMouse and releaseMouse: the mouse position is
        // the window's centre whenever the pointer's grab state changes, so
        // a screen opened from gameplay starts with the cursor in the middle
        // and the game starts with it away from the screen's last spot.
        if let Some(pos) =
            horizon_client::mouse::mouse_position_after_grab_change(capture, was_grabbed, size)
        {
            let metrics = Self::gui_metrics(size, self.settings.gui_scale_inputs());
            self.cursor = metrics.project(pos.into());
        }
        if !self.internal_grab() {
            window.set_cursor_visible(!self.captured);
        }
    }
    /// Whether the mouse pointer is grabbed (`MouseHandler.mouseGrabbed`):
    /// held and hidden in the window, turning the player in the world or read
    /// by a grabbing mod screen, as opposed to free over a screen or after
    /// `set_mouse_grabbed(false)`.
    pub(super) fn mouse_grabbed(&self) -> bool {
        self.captured
    }
    /// Grabs or releases the pointer in the world, as vanilla's
    /// `MouseHandler.grabMouse` and `releaseMouse` do when a screen closes
    /// or opens. Grabbing needs no screen open (a mod's own screen keeps
    /// `mod_screen_grab_pointer`), a player, and the window's focus here and
    /// now, and it asks the `mouse_grab_pre` hook first: a grab the window
    /// cannot take now or the hook keeps free is asked again when the focus
    /// returns. Releasing also ends a grabbing mod screen's grab and cancels
    /// the regrab owed on the focus's return. True when the pointer is
    /// grabbed after the call.
    pub(super) fn set_mouse_grabbed(&mut self, grabbed: bool) -> bool {
        // A guest's action runs on the host's window: its pointer is the
        // host's, as in `capture`.
        if self.lan_acting.is_some() {
            return grabbed && self.captured;
        }
        if !grabbed {
            self.native_screen_pointer.grab = false;
            self.regrab_on_refocus = false;
            if self.captured {
                self.capture(false);
            }
            return false;
        }
        if self.captured {
            return true;
        }
        if self.title.is_some()
            || self.screen != Screen::Playing
            || self.screen_over_playing()
            || self.remote_screen_up()
            || !self.keyboard_mouse
            || !(self.player.is_some() || self.studio.flying())
        {
            return false;
        }
        self.capture(true);
        if !self.captured {
            // Refused, unfocused or kept free by the hook: the wish is kept
            // for the focus's return, as `mod_screen_grab_pointer` keeps it.
            self.regrab_on_refocus = true;
        }
        self.captured
    }
    /// What `MouseHandler.grabMouse` looks at before it takes the pointer,
    /// for `capture` and for `capture_vanilla_grab`'s `missTime` alike.
    fn grab_guards(&self, capture: bool) -> Grab {
        Grab {
            capture,
            title_open: self.title.is_some(),
            game_focused: self.focused,
            window_focused: self.window.as_ref().is_none_or(|window| window.has_focus()),
            internal_grab: self.internal_grab(),
            unclaimed_window: self.unclaimed_window,
            scripted_run: self.scripted_run(),
            keeps_pointer: self.server_packs.prompt.is_some()
                || self.dialog_open()
                || self.command_prompt.is_some(),
        }
    }
    /// `MouseHandler.grabMouse` for vanilla's own callers that grab with no
    /// screen behind them: `LevelLoadingScreen.onClose` (through
    /// `Gui.setScreen(null)`, `capture_loaded_world`) and
    /// `MouseHandler.onButton`'s press-to-grab. Vanilla sets
    /// `missTime = 10000` inside `grabMouse`, after the window-active and
    /// already-grabbed guards, so `startAttack` stays blocked until
    /// `continueAttack` sees the button released. Horizon's simulated grabs
    /// (`internal_grab`: offscreen, unclaimed, scripted) and its
    /// refocus/settle regrabs have no vanilla grab behind them and keep
    /// plain `capture`, which never sets it.
    pub(super) fn capture_vanilla_grab(&mut self) {
        self.capture_inner(true, true);
    }
    /// The game's pointer grab leaves the system pointer where the person at the computer has
    /// it: a genuinely hidden `--offscreen` run, an agent's window no one has clicked yet, or a
    /// scripted run, which plays the game while the person may be using the computer.
    pub(super) fn internal_grab(&self) -> bool {
        (self.options.offscreen && !self.split_window)
            || self.unclaimed_window
            || self.scripted_run()
    }
    /// A person pressed a mouse button inside the agent's window (`at_unclaimed`): from now on
    /// it is a window like any other, and that press takes the pointer
    /// (`MouseHandler.onPress`) instead of attacking. The focus changes it didn't hear while
    /// unclaimed, or an agent's `pad focus`, may have left the game's idea of the focus apart
    /// from the window's: it catches up first, as a `Focused` would have told it. So do the
    /// modifiers the person holds (`held_modifiers`).
    pub(super) fn claim_window(&mut self, event_loop: &dyn EventLoopCtl) {
        self.unclaimed_window = false;
        self.captured = false;
        // A regrab owed since an agent's `pad focus false` would take the pointer as the focus
        // catches up, and the press would then attack.
        self.regrab_on_refocus = false;
        let Some(window) = &self.window else { return };
        let (id, focused) = (window.id(), window.has_focus());
        if focused != self.focused {
            self.handle_window_event(
                event_loop,
                id,
                WindowEvent::Focused(focused),
                input_trace::InputOrigin::User,
            );
        }
        if let Some(modifiers) = self.unclaimed_modifiers.take() {
            self.handle_window_event(
                event_loop,
                id,
                WindowEvent::ModifiersChanged(modifiers),
                input_trace::InputOrigin::User,
            );
        }
    }
    /// Once a scripted run is over, the person's last click into the window or away from it
    /// applies (`held_focus`), and the system pointer follows the grab the run left inside the
    /// game, as if the window had taken or released it now.
    pub(super) fn settle_after_run(&mut self, event_loop: &dyn EventLoopCtl) {
        if self.scripted_run() {
            return;
        }
        if let Some(focused) = self.focus_after_run.take() {
            let id = self
                .window
                .as_ref()
                .map_or_else(WindowId::dummy, |w| w.id());
            self.handle_window_event(
                event_loop,
                id,
                WindowEvent::Focused(focused),
                input_trace::InputOrigin::User,
            );
        }
        // Outside a run, a window whose grab is the system's holds it exactly while the game
        // has it grabbed; only a run leaves the two apart.
        {
            if !self.internal_grab() && self.captured != self.capture_mode.is_some() {
                let grab = self.captured;
                self.captured = self.capture_mode.is_some();
                self.capture(grab);
            }
        }
    }
    /// A Linux window manager can release the native pointer grab while the
    /// window remains focused. Reapply the recorded mode on the next gameplay
    /// click or wheel event, without warping the pointer or consuming input.
    pub(super) fn reassert_pointer_capture(&mut self) {
        #[cfg(target_os = "linux")]
        if self.screen == Screen::Playing
            && self.focused
            && self.captured
            && !self.options.offscreen
            && !self.internal_grab()
            && let (Some(window), Some(mode)) = (&self.window, self.capture_mode)
        {
            // The forced release/regrab workaround is specific to X11. Keep
            // Wayland's pointer constraints on the existing path until that
            // backend has equivalent validation.
            if window.xdg_toplevel().is_some() {
                return;
            }
            let other = match mode {
                CursorGrabMode::Locked => CursorGrabMode::Confined,
                CursorGrabMode::Confined => CursorGrabMode::Locked,
                CursorGrabMode::None => return,
            };
            // winit skips an identical grab request on X11. Clear its recorded mode first so a
            // compositor-released grab is actually requested again.
            let _ = window.set_cursor_grab(CursorGrabMode::None);
            self.capture_mode = if window.set_cursor_grab(mode).is_ok() {
                Some(mode)
            } else if window.set_cursor_grab(other).is_ok() {
                Some(other)
            } else {
                None
            };
            self.captured = self.capture_mode.is_some();
            window.set_cursor_visible(!self.captured);
        }
    }
    /// `GuiGraphicsExtractor.applyCursor` -> `Window.selectCursor` at the end
    /// of a frame: the cursor the frame's widgets asked for, set on the window
    /// only when it changes.
    pub(super) fn apply_cursor_icon(&mut self) {
        use horizon_client::widgets::Cursor;
        let wanted = horizon_client::widgets::take_cursor();
        // The widgets under the keyboard's hidden pointer aren't under the
        // mouse (`handleCursor` asks only for a hovered widget).
        let effective = if self.settings.allow_cursor_changes && !self.key_focus_driving() {
            wanted
        } else {
            Cursor::Arrow
        };
        if effective == self.cursor_icon || !self.keyboard_mouse {
            return;
        }
        if let Some(window) = &self.window {
            window.set_cursor(match effective {
                Cursor::Arrow => winit::window::CursorIcon::Default,
                Cursor::PointingHand => winit::window::CursorIcon::Pointer,
                Cursor::Ibeam => winit::window::CursorIcon::Text,
                Cursor::NotAllowed => winit::window::CursorIcon::NotAllowed,
                Cursor::ResizeNs => winit::window::CursorIcon::NsResize,
                Cursor::ResizeEw => winit::window::CursorIcon::EwResize,
                Cursor::ResizeAll => winit::window::CursorIcon::Move,
                Cursor::Crosshair => winit::window::CursorIcon::Crosshair,
            });
        }
        self.cursor_icon = effective;
    }
    /// LevelLoadingScreen.onClose -> Gui.setScreen(null) -> grabMouse.
    pub(super) fn capture_loaded_world(&mut self) {
        // On iOS only a mouse holds the pointer: a finger has none to hold, and
        // Horizon PE takes it on the mouse's first motion instead (ios_mouse_used).
        #[cfg(target_os = "ios")]
        if !crate::entry::ios_hardware_mouse() {
            return;
        }
        // Loading may finish after focus was lost or another screen opened.
        if self.title.is_none() && self.screen == Screen::Playing {
            self.capture_vanilla_grab();
        }
    }
    /// The window came back into focus after holding the pointer: the system
    /// dropped the grab with the focus, and vanilla's grab outlives it
    /// (`MouseHandler.mouseGrabbed` stays true while GLFW keeps the cursor
    /// mode), so the game takes the pointer again without waiting for a
    /// click. A screen that is open keeps it free, as releasing the pointer
    /// for that screen did: it is the screen, not the focus, that shows it.
    pub(super) fn regrab_on_refocus(&mut self) {
        if self.studio_up() {
            self.regrab_on_refocus = false;
            self.studio.rmb_down = false;
            self.capture(false);
            return;
        }
        let held = std::mem::take(&mut self.regrab_on_refocus);
        if native_hooks::refocus_regrabs(held, self.screen, self.native_screen_pointer.grab) {
            self.capture(true);
        }
    }
}

/// Which of the things over gameplay decides `Minecraft.pause`: a dialog is
/// its own `DialogScreen` (Minecraft set it over whatever was open) and
/// comes first, then a book, else `Gui.screen`; the win screen's poem rides
/// with its screen. `None` means that kind of screen is not open.
fn top_screen_pauses(dialog: Option<bool>, book: Option<bool>, screen: bool, win: bool) -> bool {
    dialog.or(book).unwrap_or(screen || win)
}

/// What `MouseHandler.grabMouse` looks at before it takes the pointer.
#[derive(Clone, Copy)]
struct Grab {
    capture: bool,
    /// The title screen is up. `Gui.setScreen` grabs only for a null screen.
    title_open: bool,
    game_focused: bool,
    /// `Minecraft.isWindowActive`: `window.isFocused`.
    window_focused: bool,
    /// Offscreen, unclaimed or scripted: nobody at the computer holds this pointer.
    internal_grab: bool,
    unclaimed_window: bool,
    scripted_run: bool,
    /// A pack prompt, a server dialog or the command prompt is a screen over the world.
    keeps_pointer: bool,
}

/// Whether `MouseHandler.grabMouse` sets `missTime` for this grab: the grab
/// is taken (not refused, not already held) by this window's own keyboard
/// and mouse, not a guest action on the host's window and not one of
/// Horizon's simulated grabs, which have no vanilla grab behind them.
fn grab_sets_miss_time(
    grab: Grab,
    already_grabbed: bool,
    keyboard_mouse: bool,
    guest_action: bool,
) -> bool {
    grab.capture
        && !already_grabbed
        && keyboard_mouse
        && !guest_action
        && !grab.internal_grab
        && !grab_refused(grab)
}

/// Whether `MouseHandler.grabMouse` leaves the pointer free.
fn grab_refused(grab: Grab) -> bool {
    if !grab.capture {
        return false;
    }
    if grab.title_open && !grab.internal_grab {
        return true;
    }
    let focused = grab.game_focused && (grab.internal_grab || grab.window_focused);
    (!focused && !grab.unclaimed_window && !grab.scripted_run) || grab.keeps_pointer
}

/// Whether `MouseHandler.grabMouse` is about to take a free pointer, so the
/// `mouse_grab_pre` hook fires: a grab that changes the state, for the
/// keyboard and mouse player, outside the hook itself. The caller has
/// already asked that the window can grab now (`grab_refused`) and has one.
fn grab_hook_fires(capture: bool, was_grabbed: bool, keyboard_mouse: bool, in_hook: bool) -> bool {
    capture && !was_grabbed && keyboard_mouse && !in_hook
}

/// The factor from winit's device motion to the person's motion for a grab
/// `mode`: X11's confined grab is the only one that reports every device event
/// twice (rust-windowing/winit#2846, #3773).
fn confined_grab_motion_scale(mode: Option<CursorGrabMode>, x11: bool) -> f64 {
    if x11 && matches!(mode, Some(CursorGrabMode::Confined)) {
        0.5
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Grab, confined_grab_motion_scale, grab_hook_fires, grab_refused, grab_sets_miss_time,
        studio_suppresses_focus_pause, top_screen_pauses,
    };

    #[test]
    #[ignore = "daily"]
    fn touch_can_cycle_after_gameplay_mappings_are_released() {
        use super::{KeyCode, Screen};
        use horizon_client::game_mode_switcher::{GameModeSwitcher, MODES};
        crate::game::native_entity_refs::tests::with_game(|game| {
            game.title = None;
            game.focused = true;
            game.screen = Screen::GameModeSwitcher;
            game.gamemode_switcher = Some(GameModeSwitcher::new(MODES[1], Some(MODES[0])));
            game.touchpad_debug_modifier = Some(KeyCode::F3);
            game.was_playing = true;
            game.debug_keys.modifier_down = true;
            game.track_toggle_screens();
            assert!(!game.debug_keys.modifier_down);
            for expected in [MODES[1], MODES[2], MODES[3], MODES[0]] {
                assert!(game.touchpad_debug_key(KeyCode::F4));
                assert_eq!(game.gamemode_switcher.as_ref().unwrap().selected, expected);
            }
            game.touchpad_debug_modifier = None;
            assert!(!game.touchpad_debug_key(KeyCode::F4));
        });
    }

    fn grab(
        capture: bool,
        title_open: bool,
        game_focused: bool,
        window_focused: bool,
        internal_grab: bool,
        keeps_pointer: bool,
    ) -> Grab {
        Grab {
            capture,
            title_open,
            game_focused,
            window_focused,
            internal_grab,
            unclaimed_window: false,
            scripted_run: false,
            keeps_pointer,
        }
    }

    /// Closing options over the title screen, and a window that never had the
    /// focus, must not hide the cursor. An in-game focused window still grabs.
    #[test]
    fn the_pointer_stays_free_on_the_title_screen_and_in_a_background_window() {
        assert!(grab_refused(grab(true, true, true, true, false, false)));
        assert!(grab_refused(grab(true, false, true, false, false, false)));
        assert!(!grab_refused(grab(true, false, true, true, false, false)));
        assert!(!grab_refused(grab(true, false, true, false, true, false)));
        assert!(!grab_refused(grab(false, true, true, false, false, false)));
        assert!(grab_refused(grab(true, false, true, true, false, true)));
    }

    /// `mouse_grab_pre` fires only when a grab would take a free pointer:
    /// once per free to grabbed change, for the keyboard and mouse player,
    /// and never from inside the hook itself.
    #[test]
    fn the_grab_hook_fires_only_for_a_grab_that_takes_a_free_pointer() {
        assert!(grab_hook_fires(true, false, true, false));
        assert!(!grab_hook_fires(false, false, true, false));
        assert!(!grab_hook_fires(true, true, true, false));
        assert!(!grab_hook_fires(true, false, false, false));
        assert!(!grab_hook_fires(true, false, true, true));
    }
    /// `MouseHandler.grabMouse` sets `missTime` only when it takes the
    /// pointer: a fresh grab in a focused window sets it, an already-held
    /// grab, a refused grab, a splitscreen secondary player, a guest action
    /// and a simulated grab do not.
    #[test]
    fn a_vanilla_grab_sets_miss_time_only_when_it_takes_the_pointer() {
        let fresh = grab(true, false, true, true, false, false);
        assert!(grab_sets_miss_time(fresh, false, true, false));
        assert!(!grab_sets_miss_time(fresh, true, true, false));
        assert!(!grab_sets_miss_time(
            grab(true, false, true, true, true, false),
            false,
            true,
            false
        ));
        assert!(!grab_sets_miss_time(
            grab(true, true, true, true, false, false),
            false,
            true,
            false
        ));
        assert!(!grab_sets_miss_time(
            grab(true, false, true, false, false, false),
            false,
            true,
            false
        ));
        assert!(!grab_sets_miss_time(
            grab(true, false, true, true, false, true),
            false,
            true,
            false
        ));
        assert!(!grab_sets_miss_time(fresh, false, false, false));
        assert!(!grab_sets_miss_time(fresh, false, true, true));
        assert!(!grab_sets_miss_time(
            grab(false, false, true, true, false, false),
            false,
            true,
            false
        ));
    }

    /// winit's X11 confined grab doubles every device event
    /// (rust-windowing/winit#2846, #3773): half of that stream is the person's
    /// motion, and no other grab is halved.
    #[test]
    fn only_x11s_confined_grab_halves_device_motion() {
        use winit::window::CursorGrabMode;
        assert_eq!(
            confined_grab_motion_scale(Some(CursorGrabMode::Confined), true),
            0.5
        );
        for (mode, x11) in [
            (Some(CursorGrabMode::Confined), false),
            (Some(CursorGrabMode::Locked), true),
            (Some(CursorGrabMode::Locked), false),
            (Some(CursorGrabMode::None), true),
            (None, true),
            (None, false),
        ] {
            assert_eq!(confined_grab_motion_scale(mode, x11), 1.0, "{mode:?} {x11}");
        }
    }

    #[test]
    fn studio_replay_and_freecam_never_pause_on_focus_loss() {
        assert!(studio_suppresses_focus_pause(true, false));
        assert!(studio_suppresses_focus_pause(false, true));
        assert!(!studio_suppresses_focus_pause(false, false));
    }

    /// `Minecraft.pause` asks the screen Minecraft set, and each of a dialog,
    /// a book and the win screen is a screen of its own that replaces what
    /// was open: the dialog's `pause`, the book's `BookViewScreen`/
    /// `LecternScreen`, and `WinScreen`'s `!poem` decide, not the screen
    /// underneath.
    #[test]
    fn the_screen_on_top_decides_whether_the_world_pauses() {
        // Nothing replaces the screen: its own isPauseScreen answer, with
        // the win screen's poem rule when it is the win screen.
        assert!(top_screen_pauses(None, None, true, false));
        assert!(top_screen_pauses(None, None, false, true));
        assert!(!top_screen_pauses(None, None, false, false));
        // A dialog over a pause screen: its own pause answers.
        assert!(!top_screen_pauses(Some(false), None, true, false));
        assert!(top_screen_pauses(Some(true), None, false, false));
        // A lectern's book over a pause screen does not pause; a book in
        // hand does.
        assert!(!top_screen_pauses(None, Some(false), true, false));
        assert!(top_screen_pauses(None, Some(true), false, false));
        // A dialog opens over the book.
        assert!(!top_screen_pauses(Some(false), Some(true), false, false));
    }
}

#[cfg(test)]
#[path = "tests/scoping_look_tests.rs"]
mod scoping_look_tests;

impl Game<'_> {
    pub(super) fn touchpad_menu_context(&self) -> Option<TouchpadContext> {
        if !self.touch.has_touchpad()
            || self.title.is_some()
            || self.screen_over_playing()
            || self.remote_loading()
        {
            return None;
        }
        match self.screen {
            Screen::Inventory | Screen::Creative => Some(TouchpadContext::Inventory),
            Screen::Paused => Some(TouchpadContext::Pause),
            Screen::Chat => Some(TouchpadContext::Chat),
            _ => None,
        }
    }

    pub(super) fn touch_switcher_keys(&self) -> Option<[KeyCode; 2]> {
        if self.screen != Screen::GameModeSwitcher || !self.focused {
            return None;
        }
        Some([
            self.touchpad_debug_modifier?,
            horizon_client::keybinds::key_code(self.settings.keys.get("key.debug.switchGameMode"))?,
        ])
    }

    /// The switcher is a held keyboard chord. Do not translate these fingers
    /// into menu clicks or let an unrelated finger start a world action.
    #[cfg(target_os = "ios")]
    pub(super) fn switcher_touch(
        &mut self,
        event_loop: &dyn EventLoopCtl,
        touch: &winit::event::Touch,
        keys: [KeyCode; 2],
    ) {
        use winit::event::TouchPhase;
        let Some(renderer) = &self.renderer else { return };
        let (w, h) = (renderer.config.width.max(1), renderer.config.height.max(1));
        self.touch.viewport(w, h);
        #[cfg(target_os = "ios")]
        let point = horizon_client_render::touch::ios_button_point(touch, self.window.as_deref(), [w, h]);
        #[cfg(not(target_os = "ios"))]
        let point = [touch.location.x as f32 / w as f32, touch.location.y as f32 / h as f32];
        let id = touch.id as u64;
        let start = touch.phase == TouchPhase::Started;
        if start && !self.touch.switcher_key_at(keys, point) {
            return;
        }
        if self.touch.has_touchpad() {
            self.route_touchpad_event(event_loop, touch);
        } else if start || self.touch.owns_pointer(id) {
            match touch.phase {
                TouchPhase::Started => { self.touch.update(id, point, true, false); }
                TouchPhase::Ended | TouchPhase::Cancelled => self.touch.cancel(id),
                TouchPhase::Moved => {}
            }
            self.apply_touch_key_events();
        }
    }

    fn active_touchpad_context(&self) -> Option<TouchpadContext> {
        #[cfg(target_os = "ios")]
        if crate::entry::ios_touch_hub_open() { return None; }
        if self.gamepad_hides_touch() || !self.touch.has_touchpad() || !self.focused {
            return None;
        }
        if self.touch_switcher_keys().is_some() {
            return self.touch.touchpad_context().filter(|context| context.is_world())
                .or(Some(TouchpadContext::World));
        }
        if self.gui_takes_touch() {
            self.touchpad_menu_context()
        } else {
            Some(if self.ui.hide_gui || self.touch.auxiliary_only {
                TouchpadContext::WorldShortcuts
            } else {
                TouchpadContext::World
            })
        }
    }

    pub(super) fn reset_touchpad_context(
        &mut self,
        event_loop: &dyn EventLoopCtl,
        next: Option<TouchpadContext>,
    ) {
        if !self.touch.has_touchpad() {
            return;
        }
        let previous = self.touch.touchpad_context();
        let released = self.touch.reset_touchpad(next);
        if next == Some(TouchpadContext::Chat) && previous != next {
            self.touch.clear_world_touch_for_chat();
            self.clear_pixel_touch();
        }
        if let Some(previous) = previous {
            self.apply_touchpad_edges(event_loop, previous, released, true);
        }
        self.touchpad_screen = next.map(|_| self.screen);
    }

    fn sync_touchpad_context(&mut self, event_loop: &dyn EventLoopCtl) -> Option<TouchpadContext> {
        if !self.touch.has_touchpad() {
            return None;
        }
        let next = self.active_touchpad_context();
        let continuing_debug_chord = self.touch_switcher_keys().is_some()
            && next.is_some_and(TouchpadContext::is_world);
        if self.touch.touchpad_context() != next
            || (self.touchpad_screen != next.map(|_| self.screen) && !continuing_debug_chord)
        {
            self.reset_touchpad_context(event_loop, next);
        } else if continuing_debug_chord {
            self.touchpad_screen = Some(self.screen);
        }
        next
    }

    pub(super) fn tick_touchpad(&mut self, event_loop: &dyn EventLoopCtl) {
        if let Some(context) = self.sync_touchpad_context(event_loop) {
            for edges in self.touch.touchpad_repeats(Instant::now()) {
                self.apply_touchpad_edges(event_loop, context, edges, false);
                let screen = self.touchpad_screen;
                if self.sync_touchpad_context(event_loop) != Some(context)
                    || self.touchpad_screen != screen
                {
                    break;
                }
            }
        }
    }

    fn cancel_touchpad_contact(&mut self, event_loop: &dyn EventLoopCtl, id: u64) {
        if let Some(context) = self.sync_touchpad_context(event_loop) {
            let canceled = self.touch.touchpad_contact(
                id,
                winit::event::TouchPhase::Cancelled,
                [0.0; 2],
                Instant::now(),
            );
            self.apply_touchpad_edges(event_loop, context, canceled.edges, true);
        }
    }

    pub(super) fn route_touchpad_event(
        &mut self,
        event_loop: &dyn EventLoopCtl,
        touch: &winit::event::Touch,
    ) -> bool {
        if !self.touch.has_touchpad() {
            return false;
        }
        if touch.phase == winit::event::TouchPhase::Started {
            self.cancel_touchpad_contact(event_loop, touch.id as u64);
        }
        let context = self.sync_touchpad_context(event_loop);
        let Some((width, height)) = self
            .renderer
            .as_ref()
            .map(|renderer| (renderer.config.width.max(1), renderer.config.height.max(1)))
        else {
            return false;
        };
        self.touch.viewport(width, height);
        #[cfg(target_os = "ios")]
        let point = horizon_client_render::touch::ios_button_point(
            touch, self.window.as_deref(), [width, height],
        ).map(|v| v.clamp(0.0, 1.0));
        #[cfg(not(target_os = "ios"))]
        let point = [
            (touch.location.x as f32 / width as f32).clamp(0.0, 1.0),
            (touch.location.y as f32 / height as f32).clamp(0.0, 1.0),
        ];
        let w = width as f32;
        let h = height as f32;
        // The in-game layout editor takes the finger before the controls do.
        if self
            .touch
            .layout_edit(touch.id as u64, touch.phase, point, w / h.max(1.0))
        {
            return true;
        }
        let keyboard = if context == Some(TouchpadContext::World) {
            self.keyboard_button_rect(w, h).map(|[x, y, width, height]| {
                [x / w, y / h, width / w, height / h]
            })
        } else {
            None
        };
        let delivery = self.touch.touchpad_contact_with_keyboard(
            touch.id as u64, touch.phase, point, Instant::now(), keyboard,
        );
        if let Some(context) = context {
            self.apply_touchpad_edges(
                event_loop,
                context,
                delivery.edges,
                touch.phase == winit::event::TouchPhase::Cancelled,
            );
            // The shell sends look motion through MouseMotion while its drag owns
            // the camera. Keep contact/edge delivery above, without turning twice.
            let virtual_look = cfg!(target_os = "ios") && crate::entry::ios_virtual_mouse();
            if delivery.swipe != [0.0; 2] && !(context.is_world() && virtual_look) {
                if context.is_world() {
                    let degrees = horizon_client_render::touch::camera_delta(
                        delivery.swipe, width, height, &self.touch.settings,
                    );
                    let damping = self.touch_look_damping();
                    self.look_turn(
                        f64::from(degrees[0]) / 0.15 * damping,
                        f64::from(degrees[1]) / 0.15 * damping,
                    );
                } else if self.touchpad_menu_context() == Some(context)
                    && self.menu_mouse_touch.is_none()
                {
                    let device_id = winit::event::DeviceId::dummy();
                    self.handle_window_event_inner(event_loop, WindowEvent::CursorMoved {
                        device_id: device_id.clone(), position: touch.location,
                    });
                    if self.drag_button.is_none() {
                        self.handle_window_event_inner(event_loop, WindowEvent::MouseWheel {
                            device_id,
                            delta: winit::event::MouseScrollDelta::PixelDelta(
                                winit::dpi::PhysicalPosition::new(
                                    f64::from(delivery.swipe[0] * w),
                                    f64::from(delivery.swipe[1] * h),
                                ),
                            ),
                            phase: winit::event::TouchPhase::Moved,
                        });
                    }
                }
            }
            self.sync_touchpad_context(event_loop);
        }
        delivery.consumed
    }

    fn apply_touchpad_edges(
        &mut self,
        event_loop: &dyn EventLoopCtl,
        context: TouchpadContext,
        edges: Vec<TouchpadEdge>,
        canceled: bool,
    ) {
        for edge in edges {
            match edge {
                TouchpadEdge::Press(input) | TouchpadEdge::ComboPress(input) => {
                    // A control that went down under the finger ticks, as on the phone's
                    // own touch controls. The shell plays it on the device's haptics.
                    crate::entry::push_ios_touch_haptic(0);
                    self.set_touchpad_input(event_loop, context, input, true)
                }
                TouchpadEdge::Release(input) => {
                    if canceled && self.screen != Screen::GameModeSwitcher
                        && let TouchpadInput::Key(key) = input
                        && self.touchpad_debug_modifier == Some(key)
                        && !self.physical_keys.contains(&key)
                    {
                        self.touchpad_debug_modifier = None;
                        self.debug_keys.reset();
                    }
                    self.set_touchpad_input(event_loop, context, input, false);
                }
                TouchpadEdge::Click(input) => {
                    self.set_touchpad_input(event_loop, context, input, true);
                    if !self.touch.touchpad_input_held(input) {
                        self.set_touchpad_input(event_loop, context, input, false);
                    }
                }
                TouchpadEdge::Modifier(key, pressed) => {
                    horizon_client_input::modifiers::set_key(
                        &mut self.touchpad_modifiers,
                        &mut self.touchpad_modifier_keys,
                        key,
                        pressed,
                    );
                }
            }
        }
    }

    fn touchpad_debug_key(&mut self, key: KeyCode) -> bool {
        let name = horizon_client::keybinds::key_name(key);
        let modifier = name == Some(self.settings.keys.get("key.debug.modifier"));
        let overlay = name == Some(self.settings.keys.get("key.debug.overlay"));
        if modifier {
            self.touchpad_debug_modifier = Some(key);
        }
        // Opening the switcher clears gameplay mappings in track_toggle_screens.
        // The touch contact still owns the modifier until its finger lifts.
        let cycle = self.touch_switcher_keys().is_some_and(|keys| keys[1] == key);
        (modifier || overlay || self.debug_keys.modifier_down || cycle)
            && self.debug_key(key, horizon_client::debug_keys::KeyAction::Press)
    }

    fn set_touchpad_input(
        &mut self,
        event_loop: &dyn EventLoopCtl,
        context: TouchpadContext,
        input: TouchpadInput,
        pressed: bool,
    ) {
        use horizon_client_input::held::Source;
        match input {
            TouchpadInput::Builtin(control) => self.touch.activate_touchpad_control(control, pressed),
            TouchpadInput::Paddle(left) => {
                if pressed {
                    self.touch.pulse_touchpad_paddle(left);
                }
            }
            TouchpadInput::Keyboard => {
                if pressed {
                    self.toggle_keyboard_input();
                }
            }
            TouchpadInput::Key(key) => {
                if pressed && context.is_world() && self.touchpad_debug_key(key) {
                    self.with_user_input(true, |game| game.touch_key_input(key, pressed));
                    return;
                }
                if !pressed && self.touchpad_debug_modifier == Some(key) {
                    self.touchpad_debug_modifier = None;
                    if !self.physical_keys.contains(&key) {
                        self.debug_key(key, horizon_client::debug_keys::KeyAction::Release);
                    }
                }
                let _ = self.mapped_key_from_source(key, pressed, false, Source::Touchpad);
                self.with_user_input(true, |game| game.touch_key_input(key, pressed));
            }
            TouchpadInput::Mouse(button) => {
                let accepted = self.with_user_input(true, |game| {
                    game.touch_mouse_button_input(button, pressed)
                });
                if !accepted {
                    return;
                }
                if context.is_world() {
                    let _ = self.mouse_mapping(button, pressed, Source::Touchpad);
                } else if self.touchpad_menu_context() == Some(context)
                    && self.touchpad_screen == Some(self.screen)
                {
                    self.handle_window_event_inner(
                        event_loop,
                        WindowEvent::MouseInput {
                            device_id: winit::event::DeviceId::dummy(),
                            state: if pressed {
                                ElementState::Pressed
                            } else {
                                ElementState::Released
                            },
                            button,
                        },
                    );
                } else if !pressed && self.drag_button == Some(button) {
                    self.track_drag_button(button, false);
                }
                self.with_user_input(true, |game| game.touch_mouse_button_post(button, pressed));
            }
        }
    }
}
