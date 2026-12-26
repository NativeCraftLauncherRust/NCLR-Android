// Adapted from Starling (https://github.com/starling-client/starling, `android` branch at
// 150a414b09a1, `crates/horizon-client-render/src/touch.rs`), written by Vasysik and the
// Starling contributors. Copyright (c) 2026 Ludovic Marie and the Horizon contributors, under the
// same MIT license as Horizon (LICENSE at the repository root).

//! On-screen touch controls for touch-screen devices (Android first). Nothing
//! here runs unless a touch surface is in use.
//!
//! [`TouchControls`] turns fingers into the controller state the game already
//! reads ([`PadState`]). Each finger gets a role when it lands (the joystick or
//! D-pad, a button, or a look gesture on the world) and keeps it until it
//! lifts, so moving, looking and pressing never take each other's fingers.
pub mod aim;
mod custom;
mod draw;
mod pixel;
pub(crate) mod bedrock;
mod pixel_controls;
pub mod touchpad;
pub mod layout;
pub use aim::{
    attack_indicator, camera_delta, hotbar_slot, item_places_entity_on_tap, item_uses_on_tap,
    projectile_crosshair, screen_direction,
};
pub use custom::CustomButton;
pub use layout::{Control, Mode, Placement, Settings};

use crate::gamepad::{Button, PadState};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// A world touch held this long without dragging becomes a hold (mining, eating).
const HOLD_DELAY: Duration = Duration::from_millis(350);
/// How long the marker of a short world tap stays.
const MARKER_TIME: Duration = Duration::from_millis(180);
/// Two taps on the D-pad's sneak button closer than this toggle crouching.
const DOUBLE_TAP: Duration = Duration::from_millis(300);
/// A look finger that moves farther than this (a fraction of the surface
/// height) is a camera drag, not a tap.
const DRAG_SLOP: f32 = 0.018;
/// The swap-hands action a [`Control::Offhand`] tap sends.
const SWAP_HANDS: &str = "action:key.swapOffhand";

/// What a finger does, decided when it lands.
#[derive(Clone, Copy, Debug)]
enum Role {
    /// Drives the joystick or D-pad, measured from this anchor.
    Move([f32; 2]),
    /// Turns the camera; without a drag, a short tap or a long hold acts on
    /// the world where it landed.
    Look {
        start: [f32; 2],
        since: Instant,
        /// Moved past [`DRAG_SLOP`]: a camera turn, not a tap.
        dragged: bool,
        /// Whether a hold uses the item (eat, draw a bow) instead of mining,
        /// as [`TouchControls::hold_uses_item`] said when the finger landed.
        held_use: bool,
        /// Became a hold before it dragged; it keeps acting while it turns.
        committed: bool,
    },
    /// A ground sneak click, completed only by an uncancelled lift.
    PixelSneakTap {
        start: [f32; 2],
        since: Instant,
        valid: bool,
    },
    /// Landed on a control that acted at once; nothing more until it lifts.
    Ignore,
    /// Holds the shield up.
    Shield,
    /// One of a boat's independent paddle controls.
    Paddle(bool),
    /// Holds a controller button.
    Button(Button),
    Extra(usize),
    Debug,
}

// UIKit delivers points local to the view. A resized or scaled drawable
// fills the view, so a size difference is a ratio, not a centred inset.
#[cfg(any(target_os = "ios", test))]
fn view_fraction(location: [f64; 2], view: [u32; 2], surface: [u32; 2]) -> [f32; 2] {
    let extent = if view.contains(&0) { surface } else { view };
    std::array::from_fn(|i| (location[i] / f64::from(extent[i].max(1))) as f32)
}

#[cfg(target_os = "ios")]
pub fn ios_button_point(
    touch: &winit::event::Touch,
    window: Option<&winit::window::Window>,
    surface: [u32; 2],
) -> [f32; 2] {
    let view = window.map_or(surface, |w| {
        let size = w.inner_size();
        [size.width, size.height]
    });
    view_fraction([touch.location.x, touch.location.y], view, surface)
}

#[cfg(test)]
#[test]
fn button_positions_follow_the_local_view() {
    for (view, surface) in [
        ([2732, 2048], [2049, 1536]),
        ([1194, 1668], [2388, 1668]),
        ([2048, 2732], [2732, 2048]),
        ([2622, 1206], [2622, 1206]),
    ] {
        for expected in [[0.0, 0.0], [0.125, 0.75], [0.875, 0.25], [1.0, 1.0]] {
            let location = std::array::from_fn(|i| f64::from(expected[i]) * f64::from(view[i]));
            assert_eq!(view_fraction(location, view, surface), expected);
        }
    }
    assert_eq!(view_fraction([50., 25.], [0, 0], [100, 100]), [0.5, 0.25]);
}

/// A control's touch area, with a little slop so a finger near the rim
/// still presses it. The drawn disc stays the placement's size.
fn hit(rect: [f32; 4], point: [f32; 2]) -> bool {
    let pad = 0.018;
    point[0] >= rect[0] - pad
        && point[0] <= rect[0] + rect[2] + pad
        && point[1] >= rect[1] - pad
        && point[1] <= rect[1] + rect[3] + pad
}

/// The on-screen controls' input state. The game feeds it touches with
/// [`Self::update`] and reads [`Self::poll_state`] once a tick.
#[derive(Default)]
pub struct TouchControls {
    pub settings: Settings,
    toggled: std::collections::BTreeSet<usize>,
    extra_latched: std::collections::BTreeSet<usize>,
    swipe_fingers: std::collections::BTreeSet<u64>,
    /// The game needs the crosshair whatever the scheme.
    pub force_crosshair: bool,
    /// The held item is aimed along the crosshair ([`projectile_crosshair`]).
    pub projectile_crosshair: bool,
    /// The player has a shield, so the shield button may show.
    pub shield_available: bool,
    /// Only the shortcut buttons (chat, pause, settings, F3, F5): a keyboard
    /// or controller moves the player.
    pub auxiliary_only: bool,
    /// The use button would act on what the crosshair points at (shown with
    /// `contextual_interact` in the tap schemes).
    pub context_use: bool,
    /// Flying: jump and sneak move up and down.
    pub vertical_movement: bool,
    pub swimming: bool,
    pub mounted: bool,
    pub boat: bool,
    pub mount_can_jump: bool,
    pub mount_jump_charge: f32,
    pub hud_hidden: bool,
    pub context_label: Option<String>,
    /// The player is sneaking: the sneak button shows held.
    pub sneaking: bool,
    /// How far the block under a world hold is broken (0..1), drawn in the
    /// touch marker.
    pub break_progress: f32,
    /// The inventory is open: see [`Self::inventory_update`].
    pub inventory_mode: bool,
    /// Shift is held in the inventory (the sneak button shows held).
    pub inventory_shift: bool,
    /// A long hold on the world uses the held item instead of mining. Read when
    /// a finger lands, so a change mid-hold (the last apple eaten) can't turn
    /// eating into mining.
    pub hold_uses_item: bool,
    /// Where this tick's world action aims (0..1 of the surface), set by
    /// [`Self::poll_state`].
    pub aim: Option<[f32; 2]>,
    /// A world hold is active this tick, and whether it uses the item.
    pub holding: bool,
    pub holding_use: bool,
    /// A button was pressed; the game plays the click and clears it.
    pub clicked: bool,
    pub chat_requested: bool,
    pub settings_requested: bool,
    pub debug_requested: bool,
    pub perspective_requested: bool,
    pub keyboard_requested: bool,
    fingers: BTreeMap<u64, (Role, [f32; 2])>,
    /// The key or action each custom button finger holds.
    custom_fingers: BTreeMap<u64, String>,
    /// useOnce: the first use of this press was delivered.
    use_once_done: bool,
    touchpad: Option<touchpad::Profile>,
    /// Where `touch-overrides.json` lives: the in-game layout editor's moves.
    home: Option<std::path::PathBuf>,
    /// The finger moving a built-in control in that editor.
    edit: Option<touchpad::Edit>,
    /// The editor's undo steps: the control and its rectangle before a change.
    layout_history: Vec<(u8, usize, [f32; 5])>,
    touchpad_contacts: touchpad::Contacts,
    touchpad_hardware_mode: bool,
    launcher_keypad: bool,
    /// Presses that must reach the game even if released before the next poll.
    pending: PadState,
    /// Key or action presses for the game's key bindings: (token, down).
    key_events: Vec<(String, bool)>,
    tap_aim: Option<[f32; 2]>,
    /// A short world tap waiting for the game: where it aims and the finger's `held_use`.
    pending_tap: Option<([f32; 2], bool)>,
    last_marker: Option<([f32; 2], Instant)>,
    last_sneak_tap: Option<Instant>,
    /// The experimental D-pad's double-tap crouch latch.
    pixel_sneak_latched: bool,
    sprint_latched: bool,
    touchpad_sprint_used: bool,
    touchpad_sprint_pulse: bool,
    touchpad_sprint_pulsed: bool,
    touchpad_paddles_pulse: [bool; 2],
    aspect: f32,
}

impl TouchControls {
    /// Whether attack and use act on the crosshair rather than on a tap.
    pub fn crosshair(&self) -> bool {
        self.force_crosshair || self.settings.crosshair()
    }

    /// The system-keyboard button in GUI pixels. A safe origin in viewport
    /// fractions anchors the stock world button.
    pub fn keyboard_rect(&self, width: f32, height: f32, safe_origin: Option<[f32; 2]>) -> [f32; 4] {
        let placement = if self.has_touchpad() {
            self.touchpad_keyboard_placement(safe_origin)
        } else {
            self.placement(Control::Keyboard)
        };
        let [x, y, w, h] = placement.rect(self.aspect());
        [x * width, y * height, w * width, h * height]
    }

    /// The surface size in pixels; controls stay square on any shape.
    pub fn viewport(&mut self, width: u32, height: u32) {
        self.aspect = width.max(1) as f32 / height.max(1) as f32;
    }


    fn aspect(&self) -> f32 {
        if self.aspect > 0.0 {
            self.aspect
        } else {
            16.0 / 9.0
        }
    }

    /// Where a dynamic joystick may appear, as `[x, y, w, h]`: a strip
    /// `dynamic_area_x` of the width wide on the joystick's side, and
    /// `dynamic_area_y` of the height tall centred on it. Touches outside it
    /// stay camera gestures.
    pub fn dynamic_area(&self) -> [f32; 4] {
        let home = self.placement(Control::Move);
        let width = self.settings.dynamic_area_x.clamp(0.0, 1.0);
        let height = self.settings.dynamic_area_y.clamp(0.0, 1.0);
        let y = (home.center[1] - height / 2.0).clamp(0.0, 1.0 - height);
        let x = if home.center[0] < 0.5 {
            0.0
        } else {
            1.0 - width
        };
        [x, y, width, height]
    }

    /// Bedrock's stock controls replace the movement control with two paddles
    /// in a boat. The launcher's own touchpad keeps its ordinary movement
    /// control there, so its vertical axis still reaches forward and backward.
    fn uses_boat_paddles(&self) -> bool {
        self.boat && self.settings.experimental_pixel_touch && !self.has_touchpad()
    }

    fn dynamic_joystick(&self) -> bool {
        self.settings.dynamic_joystick && !self.settings.dpad() && !self.uses_boat_paddles()
    }

    /// The shortcuts that stay with [`Self::auxiliary_only`].
    fn auxiliary_control(c: Control) -> bool {
        matches!(
            c,
            Control::Pause
                | Control::Chat
                | Control::Settings
                | Control::Debug
                | Control::Perspective
        )
    }

    /// Whether `point` is on a visible shortcut button.
    pub fn auxiliary_at(&self, point: [f32; 2]) -> bool {
        self.custom_at(point).is_some()
            || Control::ALL.into_iter().any(|c| {
                Self::auxiliary_control(c)
                    && self.visible(c)
                    && hit(self.placement(c).rect(self.aspect()), point)
            })
    }

    /// The visible control under `point`, the last-drawn one first.
    pub fn control_at(&self, point: [f32; 2]) -> Option<Control> {
        if self.settings.experimental_pixel_touch {
            return self.pixel_control_at(point);
        }
        Control::ALL.into_iter().rev().find(|&c| {
            if !self.visible(c) {
                return false;
            }
            if c == Control::Move && self.dynamic_joystick() {
                let area = self.dynamic_area();
                return !self.inventory_mode
                    && area[2] > 0.0
                    && area[3] > 0.0
                    && !self.moving()
                    && layout::contains(area, point);
            }
            hit(self.placement(c).rect(self.aspect()), point)
        })
    }

    fn moving(&self) -> bool {
        self.touchpad_movement_point().is_some() || self.fingers
            .values()
            .any(|(r, _)| matches!(r, Role::Move(_)))
    }

    /// The player's explicit sprint choice for the current joystick gesture.
    pub fn touchpad_sprint(&self) -> Option<bool> {
        if !self.has_touchpad() || !self.settings.bedrock_joystick || self.boat {
            return None;
        }
        if self.settings.sprint_with_joystick {
            // Report false inside the rim so vanilla releases a latched sprint
            // even when the stick is still far enough forward to keep running.
            let point = self.touchpad_movement_point()?;
            let movement = self.placement(Control::Move);
            return Some(movement.center[1] - point[1] > movement.size * 0.5);
        }
        if !self.moving() || !self.visible(Control::Sprint) {
            return None;
        }
        self.touchpad_sprint_selection()
    }

    fn touchpad_sprint_selection(&self) -> Option<bool> {
        let held = self.touchpad_input_held(touchpad::Input::Builtin(Control::Sprint));
        (self.touchpad_sprint_used || self.touchpad_builtin_trigger(Control::Sprint) == touchpad::Trigger::Tap)
            .then_some(held || self.touchpad_sprint_pulsed)
    }

    /// Whether this finger belongs to the touch controls.
    pub fn owns_pointer(&self, id: u64) -> bool {
        self.fingers.contains_key(&id) || self.custom_fingers.contains_key(&id)
    }

    /// Hands a finger to something else (a menu) until it lifts.
    pub fn ignore(&mut self, id: u64) {
        self.swipe_fingers.remove(&id);
        match self.fingers.get(&id) {
            Some((Role::PixelSneakTap { .. }, _)) => self.last_sneak_tap = None,
            _ => {}
        }
        self.fingers.insert(id, (Role::Ignore, [0.0; 2]));
    }

    /// Presses `button` for one poll.
    pub fn tap(&mut self, button: Button) {
        self.pending.set(button, true);
    }

    fn visible(&self, c: Control) -> bool {
        if !self.show_world_touch_control(c) {
            return false;
        }
        let visibility = self.settings.button_visibility[c as usize];
        if self.settings.experimental_pixel_touch {
            if self.hud_hidden && !Self::auxiliary_control(c) { return false; }
            if self.mounted && c == Control::Jump && !self.mount_can_jump { return false; }
            if self.boat && c == Control::Sprint { return false; }
            if c == Control::Keyboard { return false; }
        }
        if c == Control::Shield
            && (!self.shield_available
                || (self.force_crosshair
                    && visibility == layout::FOLLOW_SCHEME
                    && self.settings.button_visibility[Control::Use as usize]
                        == layout::FOLLOW_SCHEME))
        {
            // A forced crosshair brings back the use button, which raises the shield too.
            return false;
        }
        if self.auxiliary_only && !Self::auxiliary_control(c) {
            return false;
        }
        if self.force_crosshair
            && matches!(c, Control::Attack | Control::Use)
            && visibility == layout::FOLLOW_SCHEME
        {
            return true;
        }
        self.settings.visible(c)
            || (c == Control::Use
                && visibility != layout::HIDDEN
                && (self.settings.contextual_interact || self.settings.experimental_pixel_touch)
                && (self.context_use
                    || self.touchpad_input_held(touchpad::Input::Builtin(Control::Use))
                    || self
                        .fingers
                        .values()
                        .any(|(r, _)| matches!(r, Role::Button(Button::LeftTrigger)))))
    }

    /// Where a control is on this surface: the saved placement, scaled by
    /// `button_scale` and kept on screen.
    fn placement(&self, c: Control) -> Placement {
        if self.settings.experimental_pixel_touch
        {
            return self.pixel_placement(c);
        }
        let aspect = self.aspect();
        let mut p = self.settings.placement(c);
        let factory_swap = c == Control::Offhand
            && self.settings.layouts[self.settings.mode.index()][c as usize].center == [0.80, 0.96]
            && p.size == 0.075;
        // On tall surfaces the factory top row would overlap: spread it out.
        // Moved buttons and every landscape layout stay where they were saved.
        if aspect < 1.0 && p.center[1] == 0.055 && p.size == 0.075 {
            let mirror = |x: f32| {
                if self.settings.left_handed {
                    1.0 - x
                } else {
                    x
                }
            };
            let top = match c {
                Control::Debug => Some((0.42, 0.18)),
                Control::Chat => Some((0.46, 0.34)),
                Control::Pause => Some((0.50, 0.50)),
                Control::Settings => Some((0.54, 0.66)),
                Control::Perspective => Some((0.58, 0.82)),
                _ => None,
            };
            if let Some((old, new)) = top
                && (p.center[0] - mirror(old)).abs() < 0.0001
            {
                p.center[0] = mirror(new);
                p.size = p.size.min(aspect * 0.12);
            }
        }
        let mut p = self.fit(p);
        if factory_swap {
            // The factory swap button sits beside inventory, in button sizes,
            // so it never covers the jump, sneak or sprint buttons.
            let inventory = self.placement(Control::Inventory);
            let side = if self.settings.left_handed { -1.0 } else { 1.0 };
            let half = p.effective_width() / aspect / 2.0;
            p.center[0] = (inventory.center[0]
                + side * ((inventory.effective_width() + p.effective_width()) / 2.0 + 0.015) / aspect)
                .clamp(half, 1.0 - half);
        }
        p
    }

    /// Scales a placement by `button_scale` and keeps it inside the surface.
    fn fit(&self, mut p: Placement) -> Placement {
        let aspect = self.aspect();
        let scale = self.settings.button_scale;
        let width = if p.width.is_finite() && p.width > 0.0 {
            p.width * scale
        } else {
            p.size * scale
        };
        p.size = (p.size * self.settings.button_scale).min(aspect).min(1.0);
        p.width = width.min(aspect).min(1.0);
        let half = [p.width / aspect / 2.0, p.size / 2.0];
        for (c, half) in p.center.iter_mut().zip(half) {
            *c = c.clamp(half, 1.0 - half);
        }
        p
    }

    /// The controller button a control holds, if it holds one.
    fn button(c: Control) -> Option<Button> {
        Some(match c {
            Control::Sprint => Button::LeftStick,
            Control::Jump => Button::South,
            Control::Sneak => Button::RightStick,
            Control::Attack => Button::RightTrigger,
            Control::Use | Control::Shield => Button::LeftTrigger,
            Control::Pause => Button::Start,
            Control::Inventory => Button::North,
            _ => return None,
        })
    }

    /// Whether a finger holds the shield button.
    pub fn shield_held(&self) -> bool {
        self.settings.shield_button
            && self.shield_available
            && (self.touchpad_input_held(touchpad::Input::Builtin(Control::Shield))
                || self.toggled.contains(&(Control::Shield as usize)) || self
                .fingers
                .values()
                .any(|(r, _)| matches!(r, Role::Shield)))
    }

    /// Where the touch marker goes in the tap schemes: under a look finger, or
    /// briefly where a short tap landed.
    pub fn pointer(&self) -> Option<[f32; 2]> {
        if self.crosshair() {
            return None;
        }
        self.fingers
            .values()
            .find_map(|(r, point)| matches!(r, Role::Look { .. }).then_some(*point))
            .or_else(|| {
                self.last_marker
                    .filter(|(_, t)| t.elapsed() < MARKER_TIME)
                    .map(|(p, _)| p)
            })
    }

    /// The aim point of a world action: the crosshair, or where the finger is.
    fn aim_at(&self, point: [f32; 2]) -> [f32; 2] {
        if self.settings.crosshair() || self.projectile_crosshair {
            [0.5, 0.5]
        } else {
            point
        }
    }

    fn world_gestures(&self) -> bool {
        !self.settings.crosshair() || self.settings.crosshair_gestures
    }

    /// One touch event: finger `id` at `point` (0..1 of the surface), as it
    /// lands (`started`), moves, or lifts (`ended`). Returns how far the
    /// camera should turn, in surface fractions (see [`camera_delta`]).
    pub fn update(&mut self, id: u64, point: [f32; 2], started: bool, ended: bool) -> [f32; 2] {
        if self.custom_update(id, point, started, ended) {
            return [0.0; 2];
        }
        if ended {
            self.lift(id, point);
            return [0.0; 2];
        }
        if started {
            self.land(id, point);
            return [0.0; 2];
        }
        let aspect = self.aspect();
        let sneak_rect = self.placement(Control::Sneak).rect(aspect);
        let swipe = self.swipe_fingers.contains(&id);
        let Some((role, previous)) = self.fingers.get_mut(&id) else {
            return [0.0; 2];
        };
        let attack_finger = matches!(*role, Role::Button(Button::RightTrigger));
        let turns = match role {
            Role::Look {
                start,
                since,
                dragged,
                committed,
                ..
            } => {
                if !*dragged && since.elapsed() >= HOLD_DELAY {
                    *committed = true;
                }
                *dragged |= ((point[0] - start[0]) * aspect).hypot(point[1] - start[1]) > DRAG_SLOP;
                *dragged
            }
            Role::PixelSneakTap { start, valid, .. } => {
                *valid &= ((point[0] - start[0]) * aspect).hypot(point[1] - start[1])
                    <= DRAG_SLOP
                    && layout::contains(sneak_rect, point);
                false
            }
            // Keypad owns the per-button setting even in tap and D-pad modes.
            // Never turn the camera while using inventory controls.
            Role::Button(Button::RightTrigger) => swipe && !self.inventory_mode,
            Role::Extra(_) => false,
            _ => false,
        } || (swipe && !attack_finger);
        let delta = [point[0] - previous[0], point[1] - previous[1]];
        *previous = point;
        if turns { delta } else { [0.0; 2] }
    }

    fn lift(&mut self, id: u64, point: [f32; 2]) {
        self.swipe_fingers.remove(&id);
        let Some((role, _)) = self.fingers.remove(&id) else {
            return;
        };
        match role {
            Role::Extra(index) => self.extra_release(index),
            Role::Debug => self.release_debug(),
            Role::PixelSneakTap { start, since, valid } => {
                let now = Instant::now();
                let completed = valid
                    && now.duration_since(since) < HOLD_DELAY
                    && ((point[0] - start[0]) * self.aspect()).hypot(point[1] - start[1])
                        <= DRAG_SLOP
                    && self.settings.experimental_pixel_touch
                    && !self.vertical_movement
                    && !self.swimming
                    && !self.mounted
                    && self.visible(Control::Sneak)
                    && layout::contains(self.placement(Control::Sneak).rect(self.aspect()), point);
                if !completed {
                    self.last_sneak_tap = None;
                    return;
                }
                if self.last_sneak_tap.take().is_some_and(|last| now.duration_since(last) < DOUBLE_TAP) {
                    self.pixel_sneak_latched = !self.pixel_sneak_latched;
                } else {
                    self.last_sneak_tap = Some(now);
                }
            }
            Role::Look {
                start,
                since,
                dragged,
                held_use,
                ..
            } => {
                if self.world_gestures() && !dragged && since.elapsed() < HOLD_DELAY {
                    self.tap_aim = Some(self.aim_at(start));
                    self.last_marker = Some((start, Instant::now()));
                    self.pending_tap = Some((self.aim_at(start), held_use));
                }
            }
            _ => {}
        }
    }

    pub fn cancel(&mut self, id: u64) {
        self.swipe_fingers.remove(&id);
        match self.fingers.remove(&id) {
            Some((Role::Extra(index), _)) => self.extra_release(index),
            Some((Role::Debug, _)) => self.release_debug(),
            Some((Role::PixelSneakTap { .. }, _)) => self.last_sneak_tap = None,
            _ => {}
        }
        self.pending = PadState::default();
        self.pending_tap = None;
        self.tap_aim = None;
        self.holding = false;
        self.holding_use = false;
    }

    fn release_debug(&mut self) {
        if !self.fingers.values().any(|(role, _)| matches!(role, Role::Debug)) {
            self.key_events.push(("F3".into(), false));
        }
    }

    /// The keys a button presses: its combination when it has one, its label
    /// otherwise.
    fn extra_keys(&self, index: usize) -> Vec<String> {
        let Some(button) = self.settings.extra_buttons.get(index) else {
            return Vec::new();
        };
        if button.keys.is_empty() {
            vec![button.label.clone()]
        } else {
            button.keys.clone()
        }
    }

    fn extra_release(&mut self, index: usize) {
        if self.settings.extra_buttons.get(index).is_some_and(|b| b.label == "Shift") {
            return;
        }
        for key in self.extra_keys(index).into_iter().rev() {
            self.key_events.push((key, false));
        }
    }

    fn extra_placement(&self, index: usize) -> Placement {
        self.fit(self.settings.extra_buttons[index].placement)
    }

    // Test only unclaimed starts. Moving fingers keep their original roles.
    fn guarded_joystick(&self, point: [f32; 2]) -> bool {
        let scale = self.settings.joystick_guard;
        if scale <= 0.0 || self.settings.dpad() || self.inventory_mode
            || self.uses_boat_paddles() || !self.visible(Control::Move)
        {
            return false;
        }
        let p = self.placement(Control::Move);
        let center = if self.dynamic_joystick() {
            let Some(anchor) = self.fingers.values().find_map(|(role, _)| match role {
                Role::Move(anchor) => Some(*anchor),
                _ => None,
            }) else { return false };
            anchor
        } else {
            p.center
        };
        let dx = (point[0] - center[0]) * self.aspect() / p.effective_width().max(0.001);
        let dy = (point[1] - center[1]) / p.size.max(0.001);
        dx * dx + dy * dy <= scale * scale * 0.25
    }

    fn land(&mut self, id: u64, point: [f32; 2]) {
        self.swipe_fingers.remove(&id);
        if !self.auxiliary_only && !(self.settings.experimental_pixel_touch && self.hud_hidden)
            && let Some(index) = (0..self.settings.extra_buttons.len()).rev()
            .find(|&index| layout::contains(self.extra_placement(index).rect(self.aspect()), point))
        {
            if self.settings.experimental_pixel_touch
                && self.extra_placement(index).center[1] < 0.3
            {
                return;
            }
            if self.settings.experimental_pixel_touch
                && self.extra_placement(index).center[1] < 0.3
            {
                return;
            }
            let button = &self.settings.extra_buttons[index];
            let swipe_through = button.swipe_through;
            if button.toggle {
                let down = if self.extra_latched.remove(&index) {
                    false
                } else {
                    self.extra_latched.insert(index);
                    true
                };
                if button.label != "Shift" {
                    let keys = self.extra_keys(index);
                    if down {
                        self.key_events.extend(keys.into_iter().map(|key| (key, true)));
                    } else {
                        self.extra_release(index);
                    }
                }
                self.fingers.insert(id, (Role::Ignore, point));
                if swipe_through {
                    self.swipe_fingers.insert(id);
                }
            } else if !self.fingers.values().any(|(role, _)| matches!(role, Role::Extra(i) if *i == index)) {
                if button.label == "Shift" {
                    self.pending.set(Button::RightStick, true);
                } else {
                    let keys = self.extra_keys(index);
                    for key in keys {
                        self.key_events.push((key, true));
                    }
                }
                self.fingers.insert(id, (Role::Extra(index), point));
                if swipe_through {
                    self.swipe_fingers.insert(id);
                }
            }
            return;
        }
        let control = self.control_at(point);
        let swipe_through = control.is_some_and(|c| {
            c != Control::Move && self.settings.swipe_buttons.contains(&(c as usize))
        });
        if !self.has_touchpad() && control.is_some_and(|control| self.double_tap_sneak(control)) {
            let mut valid = true;
            for (role, _) in self.fingers.values_mut() {
                if let Role::PixelSneakTap { valid: active_valid, .. } = role {
                    *active_valid = false;
                    valid = false;
                }
            }
            if !valid {
                self.last_sneak_tap = None;
            }
            self.fingers.insert(id, (Role::PixelSneakTap {
                start: point,
                since: Instant::now(),
                valid,
            }, point));
            if swipe_through {
                self.swipe_fingers.insert(id);
            }
            return;
        }
        let mut toggle = false;
        if let Some(c) = control
            && c != Control::Move
            && !matches!(c, Control::Attack | Control::Use | Control::Shield | Control::Debug)
            && self.settings.toggle_buttons.contains(&(c as usize))
        {
            if self.toggled.remove(&(c as usize)) {
                self.fingers.insert(id, (Role::Ignore, point));
                return;
            }
            self.toggled.insert(c as usize);
            toggle = true;
        }
        let role = match control {
            Some(Control::Move) if self.uses_boat_paddles() => {
                Role::Paddle(point[0] < self.placement(Control::Move).center[0])
            }
            Some(Control::Move) if !self.moving() => Role::Move(if self.dynamic_joystick() {
                point
            } else {
                self.placement(Control::Move).center
            }),
            Some(Control::Shield) => {
                self.clicked = true;
                self.pending.triggers[0] = 1.0;
                Role::Shield
            }
            Some(Control::Offhand) => {
                self.clicked = true;
                self.key_events.push((SWAP_HANDS.into(), true));
                self.key_events.push((SWAP_HANDS.into(), false));
                Role::Ignore
            }
            Some(Control::Chat) => {
                self.chat_requested = true;
                Role::Ignore
            }
            Some(Control::Settings) => {
                self.settings_requested = true;
                Role::Ignore
            }
            Some(Control::Debug) => {
                if !self.fingers.values().any(|(role, _)| matches!(role, Role::Debug)) {
                    self.key_events.push(("F3".into(), true));
                }
                Role::Debug
            }
            Some(Control::Perspective) => {
                self.perspective_requested = true;
                Role::Ignore
            }
            Some(Control::Keyboard) => {
                self.keyboard_requested = true;
                Role::Ignore
            }
            Some(Control::Sneak)
                if !toggle
                    && !self.settings.launcher_trigger_modes
                    && self.settings.mode == Mode::Dpad
                    && !self.vertical_movement
                    && !self.swimming
                    && !self.mounted =>
            {
                // The D-pad's centre crouches on a double tap.
                let now = Instant::now();
                if self
                    .last_sneak_tap
                    .take()
                    .is_some_and(|t| now.duration_since(t) < DOUBLE_TAP)
                {
                    Role::Button(Button::RightStick)
                } else {
                    self.last_sneak_tap = Some(now);
                    Role::Ignore
                }
            }
            Some(Control::Sprint) if self.settings.sprint_toggle => {
                self.sprint_latched = !self.sprint_latched;
                Role::Ignore
            }
            Some(c) => Self::button(c).map_or(Role::Ignore, Role::Button),
            None if self.guarded_joystick(point) => Role::Ignore,
            None => Role::Look {
                start: point,
                since: Instant::now(),
                dragged: false,
                held_use: self.hold_uses_item,
                committed: false,
            },
        };
        self.fingers.insert(id, (if toggle { Role::Ignore } else { role }, point));
        if swipe_through {
            self.swipe_fingers.insert(id);
        }
        // Latch the press so a tap shorter than a tick still reaches the game.
        match role {
            Role::Button(Button::LeftTrigger) => self.pending.triggers[0] = 1.0,
            Role::Button(Button::RightTrigger) => self.pending.triggers[1] = 1.0,
            Role::Button(button) => self.pending.set(button, true),
            _ => {}
        }
    }

    /// The switcher overlays the world. Keep the keypad fingers that opened
    /// it, but drop movement, mining and pending world taps as for a menu.
    pub fn clear_for_switcher(&mut self) {
        let mut held = std::mem::take(&mut self.fingers);
        held.retain(|_, (role, _)| matches!(role, Role::Debug | Role::Extra(_)));
        let latched = std::mem::take(&mut self.extra_latched);
        let events = std::mem::take(&mut self.key_events);
        self.clear();
        self.fingers = held;
        self.extra_latched = latched;
        self.key_events = events;
    }

    /// Lets go of everything: fingers, latched presses, requests. Released
    /// keys still go out through [`Self::key_events`].
    pub fn clear(&mut self) {
        self.inventory_shift = false;
        self.clear_custom();
        self.key_events.retain(|(_, down)| !*down);
        let mut pressed = std::mem::take(&mut self.extra_latched);
        pressed.extend(self.fingers.values().filter_map(|(role, _)| match role {
            Role::Extra(index) => Some(*index),
            _ => None,
        }));
        for index in pressed {
            self.extra_release(index);
        }
        if self.fingers.values().any(|(role, _)| matches!(role, Role::Debug)) {
            self.key_events.push(("F3".into(), false));
        }
        self.fingers.clear();
        self.swipe_fingers.clear();
        self.toggled.clear();
        self.last_sneak_tap = None;
        self.pixel_sneak_latched = false;
        self.sprint_latched = false;
        self.pending = PadState::default();
        self.aim = None;
        self.tap_aim = None;
        self.pending_tap = None;
        self.last_marker = None;
        self.holding_use = false;
        self.holding = false;
        self.chat_requested = false;
        self.settings_requested = false;
        self.debug_requested = false;
        self.perspective_requested = false;
        self.keyboard_requested = false;
    }

    /// A short world tap since the last call, and whether it uses the item.
    /// A tap never holds attack or use into the next tick: the game acts once
    /// at [`Self::aim`].
    /// A tap on the dedicated system-keyboard button since the last call.
    pub fn take_keyboard_request(&mut self) -> bool {
        std::mem::take(&mut self.keyboard_requested)
    }

    pub fn take_tap(&mut self) -> Option<bool> {
        self.take_tap_with_aim().map(|(_, held_use)| held_use)
    }

    /// Takes a completed world tap together with its original aim. Further
    /// polls or another world finger cannot change the queued tap's target.
    pub fn take_tap_with_aim(&mut self) -> Option<([f32; 2], bool)> {
        self.pending_tap.take()
    }

    /// Key or action presses for the game's key bindings since the last call.
    pub fn extra_attack_held(&self) -> bool {
        self.extra_held("MouseLeft")
    }

    fn extra_held(&self, label: &str) -> bool {
        self.settings.extra_buttons.iter().enumerate().any(|(index, button)| {
            (button.label == label || button.keys.iter().any(|key| key == label && label != "Shift")) &&
                (self.extra_latched.contains(&index) || self.fingers.values().any(|(role, _)| {
                    matches!(role, Role::Extra(active) if *active == index)
                }))
        })
    }

    /// A menu key under a point, for the inventory (0) or pause (1) screen.
    pub fn menu_button_at(&self, screen: u8, point: [f32; 2]) -> Option<usize> {
        self.settings
            .menu_buttons
            .iter()
            .position(|button| {
                button.screen == screen
                    && layout::contains(button.placement.rect(self.aspect()), point)
            })
    }

    pub fn menu_button_label(&self, index: usize) -> Option<&str> {
        self.settings.menu_buttons.get(index).map(|button| button.label.as_str())
    }

    /// A finger is turning the camera; gyro input pauses so both do not add.
    pub fn look_dragging(&self) -> bool {
        self.fingers.values().any(|(role, _)| {
            matches!(role, Role::Look { dragged: true, .. })
        })
    }

    /// Queues one press and release for a custom menu key.
    pub fn tap_label(&mut self, label: &str) {
        self.key_events.push((label.to_owned(), true));
        self.key_events.push((label.to_owned(), false));
    }

    pub fn key_events(&mut self) -> Vec<(String, bool)> {
        std::mem::take(&mut self.key_events)
    }

    /// This tick's controller state, with presses that already lifted, and
    /// sets [`Self::aim`], [`Self::holding`] and [`Self::holding_use`].
    pub fn poll_state(&mut self) -> PadState {
        let mut state = self.state().merge(&std::mem::take(&mut self.pending));
        let movement_pulse = self.take_touchpad_movement_pulse();
        if state.left == [0.0; 2] && let Some(point) = movement_pulse {
            self.apply_movement(&mut state, self.placement(Control::Move).center, point);
        }
        self.touchpad_paddles_pulse = [false; 2];
        self.touchpad_sprint_pulsed = std::mem::take(&mut self.touchpad_sprint_pulse);
        self.aim = self.tap_aim.take();
        self.holding_use = false;
        self.holding = false;
        if !self.world_gestures() {
            return state;
        }
        let mut hold = None;
        for (role, point) in self.fingers.values_mut() {
            if let Role::Look {
                since,
                dragged,
                held_use,
                committed,
                ..
            } = role
            {
                if !*dragged && since.elapsed() >= HOLD_DELAY {
                    *committed = true;
                }
                if !*dragged || *committed {
                    hold = Some((*point, *committed, *held_use));
                    if *committed {
                        break;
                    }
                }
            }
        }
        if let Some((point, committed, held_use)) = hold {
            self.aim = Some(self.aim_at(point));
            if committed {
                self.holding = true;
                self.holding_use = held_use;
                // Pixel controls always accept world holds, including when the
                // launcher also shows attack or use buttons. Other schemes use
                // world holds as a fallback for a missing button.
                let control = if held_use { Control::Use } else { Control::Attack };
                let extra = if held_use { "MouseRight" } else { "MouseLeft" };
                let has_button = self.visible(control)
                    || self.settings.extra_buttons.iter().any(|b| b.label == extra);
                if self.settings.experimental_pixel_touch || !has_button {
                    state.triggers[usize::from(!held_use)] = 1.0;
                }
            }
        }
        self.apply_use_once(&mut state);
        state
    }

    /// `useOnce`: one placement per press. The use trigger fires for one tick,
    /// then reads as released until the button is let go and pressed again.
    fn apply_use_once(&mut self, state: &mut PadState) {
        if !self.settings.use_once {
            return;
        }
        if state.triggers[0] <= 0.5 {
            self.use_once_done = false;
            return;
        }
        if self.use_once_done {
            state.triggers[0] = 0.0;
        } else {
            self.use_once_done = true;
        }
    }

    /// Keeps the current hold using the item, even after the last one was
    /// eaten or the target changed.
    pub fn latch_use(&mut self) {
        if let Some((Role::Look { held_use, .. }, _)) = self.fingers.values_mut().find(|(r, _)| {
            matches!(
                r,
                Role::Look {
                    committed: true,
                    ..
                }
            )
        }) {
            *held_use = true;
        }
        self.holding_use = true;
    }

    /// Play the down edge of an editable world control. Its ongoing state
    /// comes from the same touchpad contacts as a custom key.
    pub fn activate_touchpad_control(&mut self, control: Control, pressed: bool) {
        if !pressed {
            return;
        }
        match control {
            Control::Sprint => {
                self.touchpad_sprint_used = true;
                if self.touchpad_builtin_trigger(Control::Sprint) != touchpad::Trigger::Hold {
                    self.touchpad_sprint_pulse = true;
                }
            }
            Control::Chat => self.chat_requested = true,
            Control::Settings => self.settings_requested = true,
            Control::Perspective => self.perspective_requested = true,
            Control::Keyboard => self.keyboard_requested = true,
            Control::Offhand => {
                self.clicked = true;
                self.tap_label(SWAP_HANDS);
            }
            Control::Shield => self.clicked = true,
            _ => {}
        }
        Self::set_touchpad_pad_button(&mut self.pending, control);
    }

    pub fn pulse_touchpad_paddle(&mut self, left: bool) {
        self.touchpad_paddles_pulse[usize::from(left)] = true;
    }

    fn set_touchpad_pad_button(state: &mut PadState, control: Control) {
        match Self::button(control) {
            Some(Button::LeftTrigger) => state.triggers[0] = 1.0,
            Some(Button::RightTrigger) => state.triggers[1] = 1.0,
            Some(Button::LeftStick) | None => {}
            Some(button) => state.set(button, true),
        }
    }

    fn apply_movement(&self, state: &mut PadState, anchor: [f32; 2], point: [f32; 2]) {
        if self.settings.experimental_pixel_touch && self.settings.dpad() {
            state.left = self.pixel_move_vector(point);
            if state.left[1] > 0.5 && self.settings.sprint_with_joystick {
                state.set(Button::LeftStick, true);
            }
            return;
        }
        let radius = self.placement(Control::Move).size / 2.0;
        let raw = [
            (point[0] - anchor[0]) * self.aspect() / radius,
            (anchor[1] - point[1]) / radius,
        ];
        if self.settings.dpad() {
            let left = raw
                .map(|v| if v.abs() < 1.0 / 3.0 { 0.0 } else { v.signum() });
            state.left = left;
            if left[1] > 0.5
                && self.settings.sprint_with_joystick
            {
                state.set(Button::LeftStick, true);
            }
            return;
        }
        // A small centre dead zone, then a smooth 0..1 ramp: a
        // resting thumb does not creep the player, and a full push
        // still reaches walking speed.
        let dead = self.settings.joystick_deadzone;
        let length = raw[0].hypot(raw[1]);
        let magnitude = ((length - dead) / (1.0 - dead)).clamp(0.0, 1.0);
        let direction = if length > 0.0 {
            [raw[0] / length, raw[1] / length]
        } else {
            [0.0, 0.0]
        };
        state.left = [direction[0] * magnitude, direction[1] * magnitude];
        // Pushing forward past the joystick's rim sprints; coming
        // back inside stops.
        if raw[1] > 1.0
            && self.settings.sprint_with_joystick
        {
            state.set(Button::LeftStick, true);
        }
    }

    /// The controller state the fingers hold right now.
    pub fn state(&self) -> PadState {
        let mut state = PadState::default();
        // A legacy keypad's Shift is the same gameplay action as built-in sneak.
        state.set(Button::RightStick, self.extra_held("Shift"));
        if self.settings.experimental_pixel_touch
            && self.pixel_sneak_latched
            && !self.vertical_movement
            && !self.swimming
            && !self.mounted
            && self.visible(Control::Sneak)
        {
            state.set(Button::RightStick, true);
        }
        for control in Control::ALL {
            if !self.toggled.contains(&(control as usize)) || !self.visible(control) {
                continue;
            }
            match Self::button(control) {
                Some(Button::LeftTrigger) => state.triggers[0] = 1.0,
                Some(Button::RightTrigger) => state.triggers[1] = 1.0,
                Some(button) => state.set(button, true),
                None => {}
            }
        }
        if self.settings.sprint_toggle && self.settings.sprint_button && self.sprint_latched {
            state.set(Button::LeftStick, true);
        }
        for (role, point) in self.fingers.values() {
            match role {
                Role::Move(anchor) => self.apply_movement(&mut state, *anchor, *point),
                Role::Paddle(_) => {},
                Role::Button(Button::LeftTrigger) | Role::Shield => state.triggers[0] = 1.0,
                Role::Button(Button::RightTrigger) => state.triggers[1] = 1.0,
                Role::Button(b) => state.set(*b, true),
                Role::Look { .. }
                | Role::PixelSneakTap { .. }
                | Role::Ignore
                | Role::Extra(_)
                | Role::Debug => {}
            }
        }
        if let Some(point) = self.touchpad_movement_point() {
            self.apply_movement(&mut state, self.placement(Control::Move).center, point);
        }
        for control in Control::ALL {
            if self.touchpad_input_held(touchpad::Input::Builtin(control)) && self.visible(control) {
                Self::set_touchpad_pad_button(&mut state, control);
            }
        }
        if self.uses_boat_paddles() {
            let paddle = |left| {
                self.touchpad_paddles_pulse[usize::from(left)]
                    || self.touchpad_input_held(touchpad::Input::Paddle(left))
                    || self.fingers.values().any(|(role, _)| matches!(role, Role::Paddle(side) if *side == left))
            };
            let (left, right) = (paddle(true), paddle(false));
            state.left = match (left, right) {
                (true, true) => [0.0, 1.0],
                (true, false) => [1.0, 0.0],
                (false, true) => [-1.0, 0.0],
                _ => [0.0, 0.0],
            };
        }
        state
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod pixel_sneak_tests {
    use super::*;

    fn controls() -> TouchControls {
        let mut controls = TouchControls::default();
        controls.viewport(844, 390);
        controls.settings.experimental_pixel_touch = true;
        controls
    }

    fn complete_tap(controls: &mut TouchControls, id: u64, point: [f32; 2]) {
        controls.update(id, point, true, false);
        controls.update(id, point, false, true);
    }

    #[test]
    fn keypad_loads_legacy_and_separate_chords_with_the_same_first_key() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("keymap.json"), br#"{
            "layout":{"Ctrl":{"x":0.2,"y":0.5},"custom.a":{"x":0.5,"y":0.5},"custom.b":{"x":0.8,"y":0.5}},
            "bindings":{"Ctrl":"Ctrl+C","custom.a":"Ctrl","custom.b":"Ctrl"},
            "combinations":{"Ctrl":["Ctrl","C"],"custom.a":["Ctrl","V"]},
            "labels":{"custom.a":"Paste"}
        }"#).unwrap();
        let mut c = TouchControls::load_ios_controller(Some(dir.path()), Some("keypad"));
        c.viewport(844, 390);
        assert_eq!(c.settings.extra_buttons.len(), 3);
        assert!(c.settings.extra_buttons.iter().any(|b| b.label_text.as_deref() == Some("Paste")));
        for (x, letter) in [(0.2, "C"), (0.5, "V")] {
            complete_tap(&mut c, 1, [x, 0.5]);
            assert_eq!(c.key_events(), vec![
                ("Ctrl".into(), true), (letter.into(), true),
                (letter.into(), false), ("Ctrl".into(), false),
            ]);
        }
    }

    #[test]
    fn keypad_keeps_f3_across_switcher_frames_and_f4_taps() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("keymap.json"), br#"{
            "layout":{"F3":{"x":0.3,"y":0.5},"F4":{"x":0.7,"y":0.5}}
        }"#).unwrap();
        let mut c = TouchControls::load_ios_controller(Some(dir.path()), Some("keypad"));
        c.viewport(844, 390);
        c.update(1, [0.3, 0.5], true, false);
        assert_eq!(c.key_events(), [("F3".into(), true)]);
        for _ in 0..5 {
            c.update(2, [0.7, 0.5], true, false);
            c.clear_for_switcher();
            assert_eq!(c.key_events(), [("F4".into(), true)]);
            c.clear_for_switcher();
            c.update(2, [0.7, 0.5], false, true);
            assert_eq!(c.key_events(), [("F4".into(), false)]);
            assert!(c.owns_pointer(1));
        }
        c.update(1, [0.3, 0.5], false, true);
        assert_eq!(c.key_events(), [("F3".into(), false)]);
    }

    #[test]
    fn keypad_shift_feeds_sneak_instead_of_a_keyboard_modifier() {
        let dir = tempfile::tempdir().unwrap();
        for (mode, latched) in [("hold", false), ("toggle", true)] {
            std::fs::write(
                dir.path().join("keymap.json"),
                format!(r#"{{"layout":{{"extra":{{"x":0.5,"y":0.5,"size":0.1}}}},
                    "bindings":{{"extra":"Shift"}},"triggerModes":{{"extra":"{mode}"}}}}"#),
            )
            .unwrap();
            let mut controls = TouchControls::load_ios_controller(Some(dir.path()), Some("keypad"));
            controls.viewport(844, 390);
            let shift = [0.5, 0.5];
            controls.update(1, shift, true, false);
            assert!(controls.poll_state().held(Button::RightStick));
            assert!(controls.poll_state().held(Button::RightStick));
            controls.update(1, shift, false, true);
            assert_eq!(controls.poll_state().held(Button::RightStick), latched);
            assert!(controls.key_events().is_empty());
            controls.clear();
            assert!(!controls.poll_state().held(Button::RightStick));
        }
    }

    #[test]
    fn touchpad_descent_is_momentary_even_with_saved_sneak_modes() {
        use touchpad::Context;
        use winit::event::TouchPhase::{Cancelled, Ended, Started};

        let dir = tempfile::tempdir().unwrap();
        for movement in ["dpad", "joystick"] {
            for (version, trigger) in [(0, "tap"), (1, "tap"), (1, "hold"), (1, "repeat")] {
                let profile = serde_json::json!({
                    "version": 1, "buttonModesVersion": version, "movement": movement,
                    "layouts": {"world": [{
                        "id": "sneak", "trigger": trigger,
                        "x": 0.72, "y": 0.88, "width": 0.09, "height": 0.09
                    }]}
                });
                std::fs::write(dir.path().join("touchpad.json"), profile.to_string()).unwrap();
                let mut controls = TouchControls::load_ios_controller(Some(dir.path()), Some("touchpad"));
                controls.viewport(844, 390);
                controls.reset_touchpad(Some(Context::World));
                if trigger == "repeat" {
                    let sneak = controls.placement(Control::Sneak).center;
                    let now = Instant::now();
                    assert!(controls.touchpad_contact(2, Started, sneak, now).consumed);
                    controls.set_player_context(false, true, false, false);
                    assert!(controls.touchpad_repeats(now + Duration::from_secs(1)).is_empty());
                    assert!(controls.touchpad_contact(2, Ended, sneak, now).consumed);
                }
                for (flying, swimming) in [(true, false), (false, true)] {
                    controls.set_player_context(flying, swimming, false, false);
                    let down = controls.placement(Control::Sneak).center;
                    assert_eq!(controls.control_at(down), Some(Control::Sneak));
                    for release in [Ended, Cancelled] {
                        let now = Instant::now();
                        assert!(controls.touchpad_contact(1, Started, down, now).consumed);
                        assert!(controls.poll_state().held(Button::RightStick));
                        assert!(controls.poll_state().held(Button::RightStick));
                        controls.touchpad_contact(1, release, down, now);
                        assert!(!controls.poll_state().held(Button::RightStick));
                    }
                }
            }
        }
    }

    #[test]
    fn touchpad_dpad_sneak_switches_on_completed_double_taps() {
        use touchpad::Context;
        use winit::event::TouchPhase::{Ended, Moved, Started};

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("touchpad.json"), r#"{
            "version":1,"buttonModesVersion":1,"movement":"dpad","layouts":{"world":[{
                "id":"sneak","trigger":"hold","swipe":true,"x":0.72,"y":0.88,"width":0.09,"height":0.09
            }]}
        }"#).unwrap();
        let mut controls = TouchControls::load_ios_controller(Some(dir.path()), Some("touchpad"));
        controls.viewport(844, 390);
        controls.reset_touchpad(Some(Context::World));
        let at = controls.placement(Control::Move).center;
        let now = Instant::now();
        assert_eq!(controls.control_at(at), Some(Control::Sneak));
        let moved = [at[0] + 0.125, at[1]];
        assert!(controls.touchpad_contact(1, Started, at, now).consumed);
        let [dx, dy] = controls.touchpad_contact(1, Moved, moved, now).swipe;
        assert!((dx - 0.125).abs() < 0.00001);
        assert_eq!(dy, 0.0);
        controls.touchpad_contact(1, Ended, at, now);
        assert!(!controls.poll_state().held(Button::RightStick));

        for (id, crouching) in [(2, false), (3, true), (4, true), (5, false)] {
            let down = now + Duration::from_millis(id * 80);
            controls.touchpad_contact(id, Started, at, down);
            assert_eq!(controls.poll_state().held(Button::RightStick), matches!(id, 4 | 5));
            controls.touchpad_contact(id, Ended, at, down + Duration::from_millis(30));
            assert_eq!(controls.poll_state().held(Button::RightStick), crouching);
        }

        controls.touchpad_contact(6, Started, at, now + Duration::from_secs(1));
        controls.touchpad_contact(6, Ended, at, now + Duration::from_secs(1));
        controls.touchpad_contact(7, Started, at, now + Duration::from_secs(2));
        controls.touchpad_contact(7, Ended, at, now + Duration::from_secs(2));
        assert!(!controls.poll_state().held(Button::RightStick));
    }

    #[test]
    fn pixel_sneak_double_tap_waits_for_both_releases() {
        let mut controls = controls();
        let sneak = controls.placement(Control::Sneak).center;
        assert_eq!(controls.control_at(sneak), Some(Control::Sneak));
        controls.update(1, sneak, true, false);
        assert!(controls.last_sneak_tap.is_none());
        assert!(!controls.poll_state().held(Button::RightStick));
        controls.update(1, sneak, false, true);
        assert!(controls.last_sneak_tap.is_some());
        assert!(!controls.clicked);
        controls.update(2, sneak, true, false);
        assert!(!controls.poll_state().held(Button::RightStick));
        controls.update(2, sneak, false, true);
        assert!(controls.poll_state().held(Button::RightStick));
        assert!(!controls.clicked);
        assert!(controls.last_sneak_tap.is_none());
        complete_tap(&mut controls, 3, sneak);
        assert!(controls.poll_state().held(Button::RightStick));
        complete_tap(&mut controls, 4, sneak);
        assert!(!controls.poll_state().held(Button::RightStick));
        assert!(!controls.clicked);
    }

    #[test]
    fn pixel_sneak_overlapping_contacts_do_not_seed_taps() {
        for (first, second) in [(1, 2), (2, 1)] {
            let mut controls = controls();
            let sneak = controls.placement(Control::Sneak).center;
            complete_tap(&mut controls, 0, sneak);
            controls.update(1, sneak, true, false);
            controls.update(2, sneak, true, false);
            assert!(!controls.poll_state().held(Button::RightStick));
            controls.update(first, sneak, false, true);
            controls.update(3, sneak, true, false);
            controls.update(second, sneak, false, true);
            controls.update(3, sneak, false, true);
            assert!(controls.last_sneak_tap.is_none());
            assert!(!controls.poll_state().held(Button::RightStick));
            complete_tap(&mut controls, 4, sneak);
            assert!(!controls.poll_state().held(Button::RightStick));
            complete_tap(&mut controls, 5, sneak);
            assert!(controls.poll_state().held(Button::RightStick));
        }
    }

    #[test]
    fn pixel_sneak_cancelled_click_breaks_double_tap_sequence() {
        let mut controls = controls();
        let sneak = controls.placement(Control::Sneak).center;
        complete_tap(&mut controls, 1, sneak);
        controls.update(2, sneak, true, false);
        controls.cancel(2);
        controls.update(2, sneak, false, true);
        assert!(controls.last_sneak_tap.is_none());
        complete_tap(&mut controls, 3, sneak);
        assert!(!controls.poll_state().held(Button::RightStick));
        complete_tap(&mut controls, 4, sneak);
        assert!(controls.poll_state().held(Button::RightStick));
    }

    #[test]
    fn pixel_sneak_long_press_breaks_double_tap_sequence() {
        let mut controls = controls();
        let sneak = controls.placement(Control::Sneak).center;
        complete_tap(&mut controls, 1, sneak);
        controls.update(2, sneak, true, false);
        let (Role::PixelSneakTap { since, .. }, _) = controls.fingers.get_mut(&2).unwrap() else {
            panic!("expected a sneak tap");
        };
        *since -= HOLD_DELAY;
        controls.update(2, sneak, false, true);
        assert!(controls.last_sneak_tap.is_none());
        complete_tap(&mut controls, 3, sneak);
        assert!(!controls.poll_state().held(Button::RightStick));
    }

    #[test]
    fn pixel_sneak_drag_out_and_back_breaks_double_tap_sequence() {
        let mut controls = controls();
        let sneak = controls.placement(Control::Sneak).center;
        let rect = controls.placement(Control::Sneak).rect(controls.aspect());
        let outside = [rect[0] + rect[2] + 0.01, sneak[1]];
        complete_tap(&mut controls, 1, sneak);
        controls.update(2, sneak, true, false);
        controls.update(2, outside, false, false);
        controls.update(2, sneak, false, false);
        controls.update(2, sneak, false, true);
        assert!(controls.last_sneak_tap.is_none());
        complete_tap(&mut controls, 3, sneak);
        assert!(!controls.poll_state().held(Button::RightStick));
    }

    #[test]
    fn pixel_sneak_release_outside_without_move_does_not_count_as_tap() {
        let mut controls = controls();
        let sneak = controls.placement(Control::Sneak).center;
        let rect = controls.placement(Control::Sneak).rect(controls.aspect());
        let outside = [rect[0] + rect[2] + 0.01, sneak[1]];
        complete_tap(&mut controls, 1, sneak);
        controls.update(2, sneak, true, false);
        controls.update(2, outside, false, true);
        assert!(controls.last_sneak_tap.is_none());
        complete_tap(&mut controls, 3, sneak);
        assert!(!controls.poll_state().held(Button::RightStick));
    }

    #[test]
    fn pixel_sneak_swipe_through_follows_saved_setting() {
        for swipe_through in [false, true] {
            let mut controls = controls();
            controls.settings.swipe_buttons.clear();
            if swipe_through {
                controls.settings.swipe_buttons.push(Control::Sneak as usize);
            }
            let sneak = controls.placement(Control::Sneak).center;
            let moved = [sneak[0] + DRAG_SLOP * 2.0 / controls.aspect(), sneak[1]];
            complete_tap(&mut controls, 1, sneak);
            controls.update(2, sneak, true, false);
            let delta = controls.update(2, moved, false, false);
            let expected = if swipe_through {
                [moved[0] - sneak[0], moved[1] - sneak[1]]
            } else {
                [0.0; 2]
            };
            assert_eq!(delta, expected);
            controls.update(2, sneak, false, true);
            assert!(!controls.swipe_fingers.contains(&2));
            assert!(controls.last_sneak_tap.is_none());
            assert!(!controls.poll_state().held(Button::RightStick));
        }
    }

    #[test]
    fn pixel_sneak_clear_discards_active_and_completed_taps() {
        let mut controls = controls();
        controls.settings.swipe_buttons.push(Control::Sneak as usize);
        let sneak = controls.placement(Control::Sneak).center;
        complete_tap(&mut controls, 1, sneak);
        controls.update(2, sneak, true, false);
        controls.clear();
        assert!(controls.fingers.is_empty());
        assert!(controls.swipe_fingers.is_empty());
        assert!(controls.last_sneak_tap.is_none());
        controls.update(2, sneak, false, true);
        complete_tap(&mut controls, 3, sneak);
        assert!(!controls.poll_state().held(Button::RightStick));
    }
}

#[cfg(test)]
mod pixel_interaction_tests {
    use super::*;

    fn controls() -> TouchControls {
        let mut controls = TouchControls::default();
        controls.viewport(844, 390);
        controls.settings.experimental_pixel_touch = true;
        controls
    }

    fn age_hold(controls: &mut TouchControls, id: u64) {
        let (Role::Look { since, .. }, _) = controls.fingers.get_mut(&id).unwrap() else {
            panic!("expected a world touch");
        };
        *since -= HOLD_DELAY;
    }

    #[test]
    fn pixel_interaction_overrides_saved_schemes_and_restores_them_when_disabled() {
        for (mode, split, _) in Mode::SCHEMES {
            let mut controls = controls();
            controls.settings.mode = mode;
            controls.settings.split_controls = split;
            assert!(!controls.crosshair());
            assert!(controls.world_gestures());
            assert!(!controls.visible(Control::Attack));
            assert!(!controls.visible(Control::Use));
            let json = serde_json::to_string(&controls.settings).unwrap();
            let saved: Settings = serde_json::from_str(&json).unwrap();
            assert_eq!(saved.mode, mode);
            assert_eq!(saved.split_controls, split);
            assert!(!saved.crosshair());
            controls.settings.experimental_pixel_touch = false;
            assert_eq!(controls.crosshair(), mode == Mode::Crosshair || split);
            assert_eq!(controls.settings.mode, mode);
            assert_eq!(controls.settings.split_controls, split);
        }
    }

    #[test]
    fn pixel_interaction_launcher_defaults_enable_taps_and_holds() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("keymap.json");
        let mut keymap = serde_json::json!({
            "experimentalPixelTouch": true,
            "touchMode": "crosshair",
            "layout": {
                "move": {"x":0.14,"y":0.74,"size":0.28},
                "attack": {"x":0.93,"y":0.62,"size":0.13},
                "use": {"x":0.78,"y":0.64,"size":0.12}
            }
        });
        std::fs::write(&path, keymap.to_string()).unwrap();
        let mut controls = controls();
        controls.settings.apply_launcher_keymap(&path);
        assert_eq!(controls.settings.mode, Mode::Crosshair);
        assert!(!controls.crosshair());
        assert!(controls.visible(Control::Attack));
        assert!(controls.visible(Control::Use));
        let point = [0.6, 0.4];
        assert_eq!(controls.control_at(point), None);
        controls.update(1, point, true, false);
        controls.update(1, point, false, true);
        assert_eq!(controls.poll_state().triggers, [0.0; 2]);
        assert_eq!(controls.aim, Some(point));
        assert_eq!(controls.take_tap(), Some(false));
        controls.update(2, point, true, false);
        age_hold(&mut controls, 2);
        assert_eq!(controls.poll_state().triggers, [0.0, 1.0]);
        assert_eq!(controls.aim, Some(point));
        controls.clear();
        keymap["experimentalPixelTouch"] = false.into();
        std::fs::write(&path, keymap.to_string()).unwrap();
        controls.settings.apply_launcher_keymap(&path);
        assert!(controls.crosshair());
        controls.update(3, point, true, false);
        controls.update(3, point, false, true);
        assert_eq!(controls.take_tap(), None);
    }

    #[test]
    fn pixel_interaction_taps_aim_at_contact_and_reach_the_game_once() {
        for (mode, split, _) in Mode::SCHEMES {
            for held_use in [false, true] {
                let mut controls = controls();
                controls.settings.mode = mode;
                controls.settings.split_controls = split;
                controls.hold_uses_item = held_use;
                let point = [0.6, 0.4];
                controls.update(1, point, true, false);
                assert_eq!(controls.pointer(), Some(point));
                assert_eq!(controls.poll_state().triggers, [0.0; 2]);
                assert!(!controls.holding);
                controls.hold_uses_item = !held_use;
                controls.update(1, point, false, true);
                assert_eq!(controls.poll_state().triggers, [0.0; 2]);
                assert_eq!(controls.aim, Some(point));
                assert_eq!(controls.take_tap(), Some(held_use));
                assert_eq!(controls.take_tap(), None);
                assert_eq!(controls.pointer(), Some(point));
                assert_eq!(controls.poll_state().triggers, [0.0; 2]);
                assert_eq!(controls.aim, None);
            }
        }
    }

    #[test]
    fn pixel_interaction_holds_mine_or_use_with_visible_action_buttons() {
        for held_use in [false, true] {
            let mut controls = controls();
            controls.settings.button_visibility[Control::Attack as usize] = layout::SHOWN;
            controls.settings.button_visibility[Control::Use as usize] = layout::SHOWN;
            controls.hold_uses_item = held_use;
            let start = [0.6, 0.4];
            controls.update(1, start, true, false);
            assert_eq!(controls.poll_state().triggers, [0.0; 2]);
            age_hold(&mut controls, 1);
            let triggers = if held_use { [1.0, 0.0] } else { [0.0, 1.0] };
            assert_eq!(controls.poll_state().triggers, triggers);
            assert!(controls.holding);
            assert_eq!(controls.holding_use, held_use);
            assert_eq!(controls.aim, Some(start));
            controls.hold_uses_item = !held_use;
            let moved = [0.66, 0.46];
            assert_ne!(controls.update(1, moved, false, false), [0.0; 2]);
            assert_eq!(controls.poll_state().triggers, triggers);
            assert_eq!(controls.holding_use, held_use);
            assert_eq!(controls.aim, Some(moved));
            controls.update(1, moved, false, true);
            assert_eq!(controls.poll_state().triggers, [0.0; 2]);
            assert!(!controls.holding);
            assert!(!controls.holding_use);
            assert_eq!(controls.take_tap(), None);
        }
    }

    #[test]
    fn pixel_interaction_drag_while_moving_and_jumping_only_turns_the_camera() {
        let mut controls = controls();
        let [x, y, w, h] = controls.placement(Control::Move).rect(controls.aspect());
        let forward = [x + w / 2.0, y + h / 6.0];
        let jump = controls.placement(Control::Jump).center;
        controls.update(1, forward, true, false);
        controls.update(2, jump, true, false);
        let start = [0.6, 0.4];
        let moved = [0.66, 0.46];
        controls.update(3, start, true, false);
        assert_ne!(controls.update(3, moved, false, false), [0.0; 2]);
        age_hold(&mut controls, 3);
        let state = controls.poll_state();
        assert_eq!(state.left, [0.0, 1.0]);
        assert!(state.held(Button::South));
        assert_eq!(state.triggers, [0.0; 2]);
        assert_eq!(controls.aim, None);
        assert!(!controls.holding);
        controls.update(3, moved, false, true);
        assert_eq!(controls.take_tap(), None);
        assert!(controls.owns_pointer(1) && controls.owns_pointer(2));
    }

    #[test]
    fn pixel_interaction_cancel_and_clear_release_world_actions() {
        for held in [false, true] {
            for clear in [false, true] {
                let mut controls = controls();
                let point = [0.6, 0.4];
                controls.update(1, point, true, false);
                if held {
                    age_hold(&mut controls, 1);
                    assert_eq!(controls.poll_state().triggers, [0.0, 1.0]);
                }
                if clear {
                    controls.clear();
                } else {
                    controls.cancel(1);
                }
                controls.update(1, point, false, true);
                assert_eq!(controls.poll_state().triggers, [0.0; 2]);
                assert_eq!(controls.aim, None);
                assert!(!controls.holding);
                assert_eq!(controls.take_tap(), None);
            }
        }
    }

    #[test]
    fn pixel_interaction_directional_items_keep_world_gestures_with_centered_aim() {
        let mut controls = controls();
        controls.force_crosshair = true;
        controls.projectile_crosshair = true;
        controls.hold_uses_item = true;
        let point = [0.6, 0.4];
        assert!(controls.crosshair());
        assert!(controls.world_gestures());
        controls.update(1, point, true, false);
        controls.update(1, point, false, true);
        assert_eq!(controls.poll_state().triggers, [0.0; 2]);
        assert_eq!(controls.aim, Some([0.5, 0.5]));
        assert_eq!(controls.take_tap(), Some(true));
        controls.update(2, point, true, false);
        age_hold(&mut controls, 2);
        assert_eq!(controls.poll_state().triggers, [1.0, 0.0]);
        assert_eq!(controls.aim, Some([0.5, 0.5]));
    }

    #[test]
    fn pixel_interaction_pending_tap_keeps_its_target_across_polls_and_other_fingers() {
        let mut controls = controls();
        let tapped = [0.6, 0.4];
        let other = [0.45, 0.3];
        controls.update(1, tapped, true, false);
        controls.update(1, tapped, false, true);
        controls.update(2, other, true, false);
        controls.poll_state();
        assert_eq!(controls.aim, Some(other));
        controls.poll_state();
        assert_eq!(controls.take_tap_with_aim(), Some((tapped, false)));
        assert_eq!(controls.take_tap_with_aim(), None);
    }
}
