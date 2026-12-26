//! The GameController bridge uses positional controls and a stable wire mask.
use super::{Button, GlyphStyle, PadSettings, PadState};

const BUTTONS: [(u32, Button); 14] = [
    (1 << 0, Button::South),
    (1 << 1, Button::East),
    (1 << 2, Button::West),
    (1 << 3, Button::North),
    (1 << 4, Button::LeftBumper),
    (1 << 5, Button::RightBumper),
    (1 << 8, Button::Select),
    (1 << 9, Button::Start),
    (1 << 10, Button::LeftStick),
    (1 << 11, Button::RightStick),
    (1 << 12, Button::DPadUp),
    (1 << 13, Button::DPadDown),
    (1 << 14, Button::DPadLeft),
    (1 << 15, Button::DPadRight),
];

pub fn decode(mask: u32, left: [f32; 2], right: [f32; 2], triggers: [f32; 2]) -> PadState {
    let axis = |value: f32, min: f32| {
        if value.is_finite() { value.clamp(min, 1.0) } else { 0.0 }
    };
    let mut state = PadState {
        left: left.map(|value| axis(value, -1.0)),
        right: right.map(|value| axis(value, -1.0)),
        triggers: triggers.map(|value| axis(value, 0.0)),
        ..PadState::default()
    };
    for (flag, button) in BUTTONS {
        state.set(button, mask & flag != 0);
    }
    state
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Sample {
    pub generation: u64,
    pub family: Option<GlyphStyle>,
    pub state: PadState,
}

#[derive(Default)]
pub struct Input {
    latest: Sample,
    pressed: u32,
    trigger_max: [f32; 2],
}

impl Input {
    pub fn set_device(&mut self, family: Option<GlyphStyle>) {
        *self = Self {
            latest: Sample {
                generation: self.latest.generation.wrapping_add(1),
                family,
                ..Sample::default()
            },
            ..Self::default()
        };
    }

    pub fn update(&mut self, state: PadState) {
        if self.latest.family.is_none() {
            return;
        }
        self.pressed |= state.buttons & !self.latest.state.buttons;
        for (peak, value) in self.trigger_max.iter_mut().zip(state.triggers) {
            *peak = peak.max(value);
        }
        self.latest.state = state;
    }

    /// Keep a press or trigger squeeze that completed between game polls.
    pub fn take(&mut self) -> Sample {
        let mut sample = self.latest;
        sample.state.buttons |= std::mem::take(&mut self.pressed);
        for (trigger, peak) in sample.state.triggers.iter_mut().zip(self.trigger_max) {
            *trigger = trigger.max(peak);
        }
        self.trigger_max = [0.0; 2];
        sample
    }
}

/// Only the control held during a handoff needs to return to neutral.
/// PadState uses bits 0..15 for digital buttons. Reserve four more here
/// for the two stick pairs and the two independent analog triggers.
const LEFT: u32 = 1 << 16;
const RIGHT: u32 = 1 << 17;
const LT: u32 = 1 << 18;
const RT: u32 = 1 << 19;

#[derive(Default)]
pub struct Handoff {
    pub generation: u64,
    held: u32,
    blocked: u32,
}

impl Handoff {
    pub fn yield_input(&mut self) {
        self.blocked |= self.held;
    }

    pub fn filter(&mut self, sample: Sample, available: bool, settings: &PadSettings) -> PadState {
        let mut state = sample.state;
        let mut held = state.buttons;
        if super::length(state.left) > settings.move_deadzone {
            held |= LEFT;
        }
        if super::length(state.right) > settings.look_deadzone {
            held |= RIGHT;
        }
        if state.triggers[0] >= settings.trigger_threshold {
            held |= LT;
        }
        if state.triggers[1] >= settings.trigger_threshold {
            held |= RT;
        }
        self.held = held;
        if self.generation != sample.generation || !available {
            self.generation = sample.generation;
            self.blocked = held;
        }
        if !available {
            return PadState::default();
        }
        self.blocked &= held;
        state.buttons &= !self.blocked;
        if self.blocked & LEFT != 0 {
            state.left = [0.0; 2];
        }
        if self.blocked & RIGHT != 0 {
            state.right = [0.0; 2];
        }
        for (i, bit) in [LT, RT].into_iter().enumerate() {
            if self.blocked & bit != 0 {
                state.triggers[i] = 0.0;
            }
        }
        state
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gamepad::{Edges, Route, route};
    use winit::{event::MouseButton, keyboard::KeyCode};

    #[test]
    fn ios_defaults_match_the_controller_layout() {
        use Button::*;
        for (action, button) in [
            ("key.jump", South), ("key.sneak", East), ("key.swapOffhand", West),
            ("key.inventory", North), ("key.use", LeftTrigger), ("key.attack", RightTrigger),
            ("pad.hotbarPrevious", LeftBumper), ("pad.hotbarNext", RightBumper),
            ("key.sprint", LeftStick), ("key.pickItem", RightStick),
            ("key.togglePerspective", DPadUp), ("key.drop", DPadDown),
            ("key.playerlist", DPadLeft), ("key.chat", DPadRight),
        ] {
            assert_eq!(PadSettings::ios_default_of(action), Some(button), "{action}");
        }
        assert_eq!(PadSettings::ios_default_of("pad.radial"), Some(Button::Select));
    }

    #[test]
    fn vertical_sensitivity_is_independent_and_old_settings_keep_their_speed() {
        use crate::gamepad::look_delta;
        let old = PadSettings::parse("lookSensitivity:0.6\n");
        let settings = PadSettings::parse("lookSensitivity:0.6\nlookSensitivityY:0.3\ninvertY:true\ntoggleSprint:true\nhideTouchControls:false\n");
        let (x, y) = look_delta([0.6, 0.6], &old, 0.1, false);
        let (new_x, new_y) = look_delta([0.6, 0.6], &settings, 0.1, false);
        assert_eq!(new_x, x);
        assert_eq!(new_y, -y / 2.0);
        assert!(settings.toggle_sprint && !settings.hide_touch_controls);
        assert_eq!(PadSettings::parse(&settings.serialize()), settings);
    }

    #[test]
    fn positional_face_buttons_and_triggers_dispatch_distinct_actions() {
        let settings = PadSettings::default();
        let mut edges = Edges::default();
        let mut check = |mask, triggers, button, action| {
            let state = decode(mask, [0.0; 2], [0.0; 2], triggers);
            assert_eq!(edges.update(&state, 0.4), [(button, true)]);
            assert_eq!(settings.actions_of(button), [action]);
            assert_eq!(edges.update(&PadState::default(), 0.4), [(button, false)]);
        };
        check(1 << 0, [0.0, 0.0], Button::South, "key.jump");
        check(0, [0.0, 1.0], Button::RightTrigger, "key.attack");
        check(0, [1.0, 0.0], Button::LeftTrigger, "key.use");
        assert_eq!(route("key.jump"), Some(Route::Key(KeyCode::Space)));
        assert_eq!(route("key.attack"), Some(Route::Mouse(MouseButton::Left)));
        assert_eq!(route("key.use"), Some(Route::Mouse(MouseButton::Right)));
        assert_eq!(decode(0xffff_ffff, [2.0, f32::NAN], [0.0; 2], [0.0; 2]).left, [1.0, 0.0]);
    }

    #[test]
    fn short_taps_survive_one_poll_and_disconnect_clears_the_buffer() {
        let mut input = Input::default();
        input.set_device(Some(GlyphStyle::Xbox));
        let tap = decode(1, [0.0; 2], [0.0; 2], [0.0, 0.8]);
        input.update(tap);
        input.update(PadState::default());
        assert_eq!(input.take().state, tap);
        assert_eq!(input.take().state, PadState::default());
        input.update(tap);
        input.set_device(None);
        assert_eq!(input.take().state, PadState::default());
    }

    #[test]
    fn touch_and_device_handoffs_wait_for_neutral() {
        let settings = PadSettings::default();
        let mut input = Input::default();
        let mut handoff = Handoff::default();
        input.set_device(Some(GlyphStyle::Xbox));
        handoff.filter(input.take(), true, &settings);
        let hold = decode(1, [0.0; 2], [0.5, 0.0], [0.0, 0.8]);
        input.update(hold);
        assert_eq!(handoff.filter(input.take(), true, &settings), hold);
        handoff.yield_input();
        assert_eq!(handoff.filter(input.take(), false, &settings), PadState::default());
        assert_eq!(handoff.filter(input.take(), true, &settings), PadState::default());
        input.update(PadState::default());
        handoff.filter(input.take(), true, &settings);
        input.update(hold);
        assert_eq!(handoff.filter(input.take(), true, &settings), hold);
        input.set_device(Some(GlyphStyle::PlayStation));
        input.update(hold);
        assert_eq!(handoff.filter(input.take(), true, &settings), PadState::default());
    }

    #[test]
    fn drift_does_not_swallow_other_controls() {
        let settings = PadSettings::default();
        let mut handoff = Handoff::default();
        let mut input = Input::default();
        input.set_device(Some(GlyphStyle::Xbox));
        input.update(decode(0, [0.2, 0.0], [0.0; 2], [0.0; 2]));
        assert_eq!(handoff.filter(input.take(), true, &settings), PadState::default());
        input.update(decode(1, [0.2, 0.0], [0.6, 0.0], [0.0, 0.9]));
        let expected = decode(1, [0.0; 2], [0.6, 0.0], [0.0, 0.9]);
        assert_eq!(handoff.filter(input.take(), true, &settings), expected);
    }

    #[test]
    fn held_button_and_trigger_rearm_independently() {
        let settings = PadSettings::default();
        let mut handoff = Handoff::default();
        let mut input = Input::default();
        input.set_device(Some(GlyphStyle::Xbox));
        let held = decode(1, [0.0; 2], [0.0; 2], [0.8, 0.0]);
        input.update(held);
        assert_eq!(handoff.filter(input.take(), false, &settings), PadState::default());
        input.update(decode(3, [0.0; 2], [0.0; 2], [0.8, 0.9]));
        let expected = decode(2, [0.0; 2], [0.0; 2], [0.0, 0.9]);
        assert_eq!(handoff.filter(input.take(), true, &settings), expected);
        input.update(PadState::default());
        handoff.filter(input.take(), true, &settings);
        input.update(held);
        assert_eq!(handoff.filter(input.take(), true, &settings), held);
    }
}
