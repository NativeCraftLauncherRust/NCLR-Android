//! Geometry and player-state wiring shared by the experimental controls' input and drawing.
use super::{Control, Placement, Role, TouchControls, bedrock, hit, layout, pixel};
use crate::gamepad::PadState;
use crate::hud::{HudAtlas, HudBatch};
use pixel::Icon;

const DIRECTIONS: [(u8, u8, Icon, [f32; 2]); 8] = [
    (1, 0, Icon::Forward, [0.0, 1.0]),
    (0, 1, Icon::Left, [-1.0, 0.0]),
    (2, 1, Icon::Right, [1.0, 0.0]),
    (1, 2, Icon::Back, [0.0, -1.0]),
    (0, 0, Icon::ForwardLeft, [-1.0, 1.0]),
    (2, 0, Icon::ForwardRight, [1.0, 1.0]),
    (0, 2, Icon::BackLeft, [-1.0, -1.0]),
    (2, 2, Icon::BackRight, [1.0, -1.0]),
];

impl TouchControls {
    /// Feed the real local player's state before polling touches and drawing the HUD.
    pub fn set_player_context(
        &mut self,
        flying: bool,
        swimming: bool,
        mounted: bool,
        sneaking: bool,
    ) {
        if (flying, swimming, mounted) != (self.vertical_movement, self.swimming, self.mounted) {
            self.pixel_sneak_latched = false;
            self.last_sneak_tap = None;
            self.reset_touchpad_sneak_trigger();
            if self.settings.experimental_pixel_touch {
                self.toggled.remove(&(Control::Sneak as usize));
                self.pending.set(crate::gamepad::Button::RightStick, false);
                for (role, _) in self.fingers.values_mut() {
                    if let Role::PixelSneakTap { valid, .. } = role {
                        *valid = false;
                    }
                }
            }
        }
        self.vertical_movement = flying;
        self.swimming = swimming;
        self.mounted = mounted;
        self.sneaking = sneaking;
    }

    /// The pad occupies three square cells and keeps a margin around the screen edges.
    pub(super) fn pixel_placement(&self, control: Control) -> Placement {
        if self.has_touchpad() {
            return self.touchpad_pixel_placement(control);
        }
        let aspect = self.aspect().max(0.1);
        let mut saved = self.settings.placement(control);
        let top_controls = [
            Control::Pause,
            Control::Chat,
            Control::Settings,
            Control::Debug,
            Control::Perspective,
        ];
        if let Some(index) = top_controls.iter().position(|key| *key == control) {
            saved.size = (0.075 * self.settings.button_scale).min(aspect * 0.15);
            saved.width = saved.size;
            saved.center = [
                0.5 + (index as f32 - 2.0) * saved.size * 1.04 / aspect,
                saved.size / 2.0 + 0.012,
            ];
            return saved;
        }
        if !matches!(
            control,
            Control::Move
                | Control::Jump
                | Control::Sneak
                | Control::Sprint
                | Control::Attack
                | Control::Use
        ) {
            return self.fit(saved);
        }
        let margin = 0.025;
        let vertical = self.vertical_movement || self.swimming;
        let attack = self.visible(Control::Attack);
        let use_button = self.visible(Control::Use);
        // Reserve descent in every state so ascent keeps the ground jump anchor.
        let count = 2 + usize::from(attack) + usize::from(use_button);
        let top = [
            Control::Chat,
            Control::Pause,
            Control::Settings,
            Control::Debug,
            Control::Perspective,
            Control::Keyboard,
        ]
        .into_iter()
        .filter(|&key| self.visible(key))
        .map(|key| self.placement(key))
        .filter(|placement| placement.center[1] < 0.3)
        .map(|placement| placement.center[1] + placement.size / 2.0 + margin)
        .fold(margin, f32::max);
        let mut pad = self.settings.placement(Control::Move);
        pad.size = (pad.size.max(0.48) * self.settings.button_scale)
            .min(0.66)
            .min(aspect * 0.54);
        let margin_x = (margin / aspect).min(0.025);
        let bank_half = pad.size / aspect / 6.0;
        let bank_x = self.settings.placement(Control::Jump).center[0]
            .clamp(bank_half + margin_x, 1.0 - bank_half - margin_x);
        let bottom_edge = [Control::Inventory, Control::Offhand, Control::Shield]
            .into_iter()
            .filter(|&key| self.visible(key))
            .map(|key| self.placement(key))
            .filter(|placement| {
                let [x, _, w, _] = placement.rect(aspect);
                placement.center[1] > 0.5 && x < bank_x + bank_half && x + w > bank_x - bank_half
            })
            .map(|placement| placement.center[1] - placement.size / 2.0 - margin)
            .fold(1.0 - margin, f32::min);
        let bank_size = (bottom_edge - top) / (count as f32 + (count - 1) as f32 * 0.04);
        pad.size = pad.size.min(bank_size * 3.0);
        pad.width = pad.size;
        let half = [pad.size / aspect / 2.0, pad.size / 2.0];
        pad.center[0] = pad.center[0].clamp(half[0] + margin_x, 1.0 - half[0] - margin_x);
        pad.center[1] = pad.center[1].clamp(half[1] + margin, 1.0 - half[1] - margin);
        if control == Control::Move {
            return pad;
        }
        let mut button = self.settings.placement(control);
        button.size = pad.size / 3.0;
        button.width = button.size;
        if control == Control::Sneak
            && self.settings.dpad()
            && !self.vertical_movement
            && !self.swimming
            && !self.mounted
        {
            button.center = pad.center;
            return button;
        }
        if control == Control::Sprint {
            let half = [button.size / aspect / 2.0, button.size / 2.0];
            button.center[0] = button.center[0].clamp(half[0] + margin_x, 1.0 - half[0] - margin_x);
            button.center[1] = button.center[1].clamp(half[1] + margin, 1.0 - half[1] - margin);
            let jump = self.pixel_placement(Control::Jump);
            let sneak = self.pixel_placement(Control::Sneak);
            let spacing = button.size * 1.04;
            let [x, y, w, h] = button.rect(aspect);
            let [pad_x, pad_y, pad_w, pad_h] = pad.rect(aspect);
            let overlaps_pad =
                x < pad_x + pad_w && x + w > pad_x && y < pad_y + pad_h && y + h > pad_y;
            if overlaps_pad
                || [jump, sneak].into_iter().any(|action| {
                    (button.center[0] - action.center[0]).abs() * aspect < spacing
                        && (button.center[1] - action.center[1]).abs() < spacing
                })
            {
                button.center[0] = if jump.center[0] >= 0.5 {
                    jump.center[0] - spacing / aspect
                } else {
                    jump.center[0] + spacing / aspect
                };
                button.center[0] =
                    button.center[0].clamp(half[0] + margin_x, 1.0 - half[0] - margin_x);
            }
            return button;
        }
        // Keep ascent at the ground jump anchor, with descent below it.
        let jump = self.settings.placement(Control::Jump);
        if control == Control::Sneak && !self.settings.dpad() && !vertical && !self.mounted {
            return self.fit(saved);
        }
        if matches!(control, Control::Jump | Control::Sneak) {
            button.center = jump.center;
        }
        let half = [button.size / aspect / 2.0, button.size / 2.0];
        button.center[0] = button.center[0].clamp(half[0] + margin_x, 1.0 - half[0] - margin_x);
        let spacing = button.size * 1.04;
        let maximum_bottom = bottom_edge - half[1] - spacing;
        let minimum_bottom = (half[1] + top + (count - 2) as f32 * spacing).min(maximum_bottom);
        let bottom = jump.center[1].clamp(minimum_bottom, maximum_bottom);
        let index = match control {
            Control::Sneak if vertical || self.mounted => -1,
            Control::Attack => 1,
            Control::Use => 1 + i32::from(attack),
            _ => 0,
        };
        if vertical && control == Control::Sneak {
            // Keep descent below ascent. The ascent centre is `bottom`; using a
            // second UI margin here reduced the gap to half a button height.
            button.center[1] = (bottom + spacing).min(1.0 - half[1] - margin);
        } else {
            button.center[1] =
                (bottom - index as f32 * spacing).clamp(half[1] + margin, 1.0 - half[1] - margin);
        }
        button
    }

    fn boat_paddles(&self) -> [[f32; 4]; 2] {
        let [x, y, w, h] = self.placement(Control::Move).rect(self.aspect());
        [
            [x, y + h / 2.0, w / 3.0, h / 3.0],
            [x + w * 2.0 / 3.0, y + h / 2.0, w / 3.0, h / 3.0],
        ]
    }

    fn pixel_cell(&self, column: u8, row: u8) -> [f32; 4] {
        let [x, y, w, h] = self.pixel_placement(Control::Move).rect(self.aspect());
        let mut rect = [
            x + f32::from(column) * w / 3.0,
            y + f32::from(row) * h / 3.0,
            w / 3.0,
            h / 3.0,
        ];
        rect
    }

    pub(super) fn pixel_move_vector(&self, point: [f32; 2]) -> [f32; 2] {
        DIRECTIONS
            .iter()
            .find(|(column, row, _, _)| layout::contains(self.pixel_cell(*column, *row), point))
            .map_or([0.0; 2], |(_, _, _, vector)| *vector)
    }

    pub(super) fn pixel_control_at(&self, point: [f32; 2]) -> Option<Control> {
        Control::ALL.into_iter().rev().find(|&control| {
            if !self.visible(control) {
                return false;
            }
            if control == Control::Move {
                if self.uses_boat_paddles() {
                    return self
                        .boat_paddles()
                        .iter()
                        .any(|rect| layout::contains(*rect, point));
                }
                if !self.settings.dpad() {
                    return if self.dynamic_joystick() {
                        !self.moving() && layout::contains(self.dynamic_area(), point)
                    } else {
                        hit(self.placement(Control::Move).rect(self.aspect()), point)
                    };
                }
                let longitudinal = self.state().left[1];
                return DIRECTIONS
                    .iter()
                    .enumerate()
                    .any(|(index, (column, row, _, vector))| {
                        (index < 4 || longitudinal * vector[1] > 0.2)
                            && layout::contains(self.pixel_cell(*column, *row), point)
                    });
            }
            let rect = self.placement(control).rect(self.aspect());
            if matches!(
                control,
                Control::Jump | Control::Sneak | Control::Sprint | Control::Attack | Control::Use
            ) {
                layout::contains(rect, point)
            } else if Self::auxiliary_control(control) {
                layout::contains(rect, point)
            } else {
                hit(rect, point)
            }
        })
    }

    pub(super) fn draw_pixel_move(
        &self,
        batch: &mut HudBatch,
        atlas: &HudAtlas,
        state: &PadState,
        preview: bool,
    ) {
        let opacity = self.pixel_placement(Control::Move).opacity;
        if self.uses_boat_paddles() {
            for (index, rect) in self.boat_paddles().into_iter().enumerate() {
                let bounds = [
                    rect[0] * batch.width,
                    rect[1] * batch.height,
                    rect[2] * batch.width,
                    rect[3] * batch.height,
                ];
                let pressed = !preview
                    && (self.touchpad_input_held(super::touchpad::Input::Paddle(index == 0))
                        || self
                            .fingers
                            .values()
                            .any(|(role, _)| matches!(role, Role::Paddle(left) if *left == (index == 0))));
                let name = if index == 0 {
                    "bedrock/04_dpad/left"
                } else {
                    "bedrock/04_dpad/right"
                };
                bedrock::button(batch, atlas, name, bounds, pressed, opacity);
            }
            return;
        }
        if !self.settings.dpad() {
            let home = self.pixel_placement(Control::Move);
            let anchor = if preview {
                None
            } else {
                self.fingers.values().find_map(|(role, _)| {
                    if let Role::Move(anchor) = role {
                        Some(*anchor)
                    } else {
                        None
                    }
                })
            };
            if self.dynamic_joystick() && anchor.is_none() && !preview {
                return;
            }
            let center = if self.dynamic_joystick() {
                anchor.unwrap_or(home.center)
            } else {
                home.center
            };
            let rect = Placement { center, ..home }.rect(self.aspect());
            let bounds = [
                rect[0] * batch.width,
                rect[1] * batch.height,
                rect[2] * batch.width,
                rect[3] * batch.height,
            ];
            bedrock::sprite(
                batch,
                atlas,
                "bedrock/03_joystick/joystick_frame",
                bounds,
                opacity,
            );
            let size = bounds[2].min(bounds[3]);
            let knob = [
                center[0] * batch.width + state.left[0] * size / 4.0 - size / 4.0,
                center[1] * batch.height - state.left[1] * size / 4.0 - size / 4.0,
                size / 2.0,
                size / 2.0,
            ];
            bedrock::sprite(
                batch,
                atlas,
                "bedrock/03_joystick/joystick_knob",
                knob,
                opacity,
            );
            return;
        }
        for (index, (column, row, icon, vector)) in DIRECTIONS.into_iter().enumerate() {
            if index >= 4 && state.left[1] * vector[1] <= 0.2 {
                continue;
            }
            let rect = self.pixel_cell(column, row);
            let bounds = [
                rect[0] * batch.width,
                rect[1] * batch.height,
                rect[2] * batch.width,
                rect[3] * batch.height,
            ];
            let pressed = !preview
                && (vector[0] == 0.0 || state.left[0] == vector[0])
                && (vector[1] == 0.0 || state.left[1] == vector[1]);
            let name = match icon {
                Icon::Forward => "up",
                Icon::Back => "down",
                Icon::Left => "left",
                Icon::Right => "right",
                Icon::ForwardLeft => "up_left",
                Icon::ForwardRight => "up_right",
                Icon::BackLeft => "down_left",
                _ => "down_right",
            };
            bedrock::button(
                batch,
                atlas,
                &format!("bedrock/04_dpad/{name}"),
                bounds,
                pressed,
                opacity,
            );
        }
    }

    fn pixel_icon(&self, control: Control) -> Option<Icon> {
        Some(match control {
            Control::Jump if self.swimming && !self.vertical_movement => Icon::SwimUp,
            Control::Jump if self.vertical_movement => Icon::FlyUp,
            Control::Jump => Icon::Jump,
            Control::Sneak if self.mounted => Icon::Stand,
            Control::Sneak if self.swimming && !self.vertical_movement => Icon::SwimDown,
            Control::Sneak if self.vertical_movement => Icon::FlyDown,
            Control::Sneak if self.sneaking || self.pixel_sneak_latched => Icon::Sneaking,
            Control::Sneak => Icon::Sneak,
            Control::Sprint => Icon::Sprint,
            _ => return None,
        })
    }

    pub(super) fn draw_pixel_button(
        &self,
        batch: &mut HudBatch,
        atlas: &HudAtlas,
        control: Control,
        bounds: [f32; 4],
        pressed: bool,
        preview: bool,
    ) -> bool {
        let name = match self.pixel_icon(control) {
            Some(Icon::SwimUp) => "05_movement_extras/waterascend",
            Some(Icon::FlyUp) => "05_movement_extras/flyingascend",
            Some(Icon::Jump) => "02_action_glyphs/jump",
            Some(Icon::Stand) => "05_movement_extras/dismount",
            Some(Icon::SwimDown) => "05_movement_extras/waterdescend",
            Some(Icon::FlyDown) => "05_movement_extras/flyingdescend",
            Some(Icon::Sneak | Icon::Sneaking) => "02_action_glyphs/sneak",
            Some(Icon::Sprint) => "02_action_glyphs/sprint",
            _ => match control {
                Control::Attack => "02_action_glyphs/attack",
                Control::Use => "02_action_glyphs/interact",
                Control::Chat => "native_so/chat",
                Control::Debug => "native_so/debug",
                Control::Perspective => "native_so/perspective",
                Control::Pause => "native_so/menu",
                Control::Settings => "native_so/hide_ui",
                Control::Offhand => "starling_open_source/offhand",
                Control::Shield => "starling_open_source/custom_shield",
                Control::Keyboard => "native_so/keyboard",
                Control::Move => return false,
                _ => "",
            },
        };
        let opacity = self.pixel_placement(control).opacity;
        let latched = !preview
            && match control {
                Control::Sneak => {
                    !self.vertical_movement
                        && !self.swimming
                        && !self.mounted
                        && (self.sneaking
                            || self.pixel_sneak_latched
                            || self.touchpad_input_held(super::touchpad::Input::Builtin(Control::Sneak)))
                }
                Control::Sprint => self.touchpad_sprint_selection() == Some(true),
                _ => false,
            };
        if control == Control::Inventory {
            bedrock::panel(batch, atlas, bounds, pressed, opacity);
            let [x, y, width, height] = bounds;
            let glyph_height = height * 0.15;
            let glyph_bounds = [
                x + width * 0.2,
                y + (height - glyph_height) / 2.0,
                width * 0.6,
                glyph_height,
            ];
            bedrock::sprite(batch, atlas, "bedrock/07_ui_misc/more-dots", glyph_bounds, opacity);
        } else {
            bedrock::button(
                batch,
                atlas,
                &format!("bedrock/{name}"),
                bounds,
                (pressed && !self.double_tap_sneak(control)) || latched,
                opacity,
            );
        }
        if !preview && control == Control::Jump && self.mount_can_jump && self.mount_jump_charge > 0.0 {
            let [x, y, width, height] = bounds;
            batch.fill(
                atlas,
                x + width * 0.1,
                y + height * 0.82,
                width * 0.8 * self.mount_jump_charge.clamp(0.0, 1.0),
                height * 0.06,
                crate::hud::rgba(90, 230, 110, 240),
            );
        }
        if !preview
            && control == Control::Use
            && let Some(label) = self.context_label.as_ref()
        {
            let [x, y, width, height] = bounds;
            let text_width = HudBatch::text_width(atlas, label);
            let tx = (x + (width - text_width) / 2.0)
                .clamp(2.0, (batch.width - text_width - 2.0).max(2.0));
            batch.fill(
                atlas,
                tx - 2.0,
                y + height + 1.0,
                text_width + 4.0,
                11.0,
                crate::hud::rgba(0, 0, 0, 150),
            );
            batch.text(
                atlas,
                label,
                tx,
                y + height + 2.0,
                crate::hud::rgba(255, 255, 255, 255),
                true,
            );
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gamepad::Button;
    use crate::touch::Mode;

    fn controls() -> TouchControls {
        let mut controls = TouchControls::default();
        controls.viewport(844, 390);
        controls.settings.experimental_pixel_touch = true;
        controls
    }

    fn center(rect: [f32; 4]) -> [f32; 2] {
        [rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0]
    }

    #[test]
    fn pixel_default_and_launcher_key_are_backward_compatible() {
        let mut settings: layout::Settings = serde_json::from_str("{}").unwrap();
        assert!(!settings.experimental_pixel_touch);
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("keymap.json");
        std::fs::write(
            &path,
            r#"{"experimentalPixelTouch":true,"touchMode":"tap","dynamicJoystick":true}"#,
        )
        .unwrap();
        settings.apply_launcher_keymap(&path);
        assert!(settings.experimental_pixel_touch);
        assert_eq!(settings.mode, Mode::Tap);
        assert!(settings.dynamic_joystick);
        settings.save(&path).unwrap();
        assert_eq!(layout::Settings::load(&path), settings);
    }

    #[test]
    fn pixel_fingers_move_slide_jump_and_cancel_independently() {
        let mut controls = controls();
        controls.settings.dynamic_joystick = true;
        let forward = center(controls.pixel_cell(1, 0));
        controls.update(1, forward, true, false);
        assert_eq!(controls.state().left, [0.0, 1.0]);
        let diagonal = center(controls.pixel_cell(2, 0));
        controls.update(1, diagonal, false, false);
        assert_eq!(controls.state().left, [1.0, 1.0]);
        let jump = controls.placement(Control::Jump).center;
        controls.update(2, jump, true, false);
        assert!(controls.poll_state().held(Button::South));
        controls.update(3, [0.55, 0.35], true, false);
        assert_ne!(controls.update(3, [0.60, 0.40], false, false), [0.0; 2]);
        controls.cancel(1);
        assert_eq!(controls.state().left, [0.0; 2]);
        assert!(controls.state().held(Button::South));
        controls.update(2, jump, false, true);
        assert!(!controls.poll_state().held(Button::South));
        assert!(controls.owns_pointer(3));
    }

    #[test]
    fn pixel_corners_appear_with_forward_and_the_airborne_center_stays_open() {
        let mut controls = controls();
        let corner = center(controls.pixel_cell(0, 0));
        assert_ne!(controls.control_at(corner), Some(Control::Move));
        controls.update(1, center(controls.pixel_cell(1, 0)), true, false);
        assert_eq!(controls.control_at(corner), Some(Control::Move));
        let middle = controls.placement(Control::Move).center;
        assert_eq!(controls.control_at(middle), Some(Control::Sneak));
        controls.set_player_context(true, false, false, false);
        assert_eq!(controls.control_at(middle), None);
    }

    #[test]
    fn pixel_smaller_corners_touch_both_adjacent_direction_keys() {
        for (width, height) in [(844, 390), (375, 812), (1194, 834), (768, 1024)] {
            for left in [false, true] {
                for scale in [0.5, 1.0, 2.5] {
                    let mut controls = controls();
                    controls.viewport(width, height);
                    controls.settings.left_handed = left;
                    controls.settings.button_scale = scale;
                    for row in [0, 2] {
                        let forward = controls.pixel_cell(1, row);
                        controls.update(1, center(forward), true, false);
                        for column in [0, 2] {
                            let corner = controls.pixel_cell(column, row);
                            let side = controls.pixel_cell(column, 1);
                            assert!((corner[2] - forward[2]).abs() < 1e-6);
                            assert!((corner[3] - side[3]).abs() < 1e-6);
                            assert!(
                                (corner[2] * width as f32 - corner[3] * height as f32).abs()
                                    < 0.001
                            );
                            let horizontal_gap = if column == 0 {
                                forward[0] - (corner[0] + corner[2])
                            } else {
                                corner[0] - (forward[0] + forward[2])
                            };
                            let vertical_gap = if row == 0 {
                                side[1] - (corner[1] + corner[3])
                            } else {
                                corner[1] - (side[1] + side[3])
                            };
                            assert!(horizontal_gap.abs() < 1e-6);
                            assert!(vertical_gap.abs() < 1e-6);
                            assert_eq!(controls.control_at(center(corner)), Some(Control::Move));
                            assert_eq!(
                                controls.pixel_move_vector(center(corner)),
                                [f32::from(column) - 1.0, 1.0 - f32::from(row)]
                            );
                        }
                        controls.cancel(1);
                    }
                }
            }
        }
    }

    #[test]
    fn pixel_backward_corners_follow_backward_movement_and_release() {
        for (column, vector) in [(0, [-1.0, -1.0]), (2, [1.0, -1.0])] {
            let mut controls = controls();
            let corner = center(controls.pixel_cell(column, 2));
            assert_ne!(controls.control_at(corner), Some(Control::Move));
            controls.update(1, center(controls.pixel_cell(1, 2)), true, false);
            assert_eq!(controls.control_at(corner), Some(Control::Move));
            assert_ne!(
                controls.control_at(center(controls.pixel_cell(column, 0))),
                Some(Control::Move)
            );
            controls.update(1, corner, false, false);
            assert_eq!(controls.poll_state().left, vector);
            let jump = controls.placement(Control::Jump).center;
            controls.update(2, jump, true, false);
            assert!(controls.poll_state().held(Button::South));
            controls.update(1, corner, false, true);
            assert_eq!(controls.poll_state().left, [0.0; 2]);
            assert_ne!(controls.control_at(corner), Some(Control::Move));
            assert!(controls.state().held(Button::South));
        }
    }

    #[test]
    fn pixel_double_tap_latches_crouch_and_vertical_context_releases_it() {
        let mut controls = controls();
        let sneak = controls.placement(Control::Sneak).center;
        controls.update(1, sneak, true, false);
        // A held first tap starts the sequence but is not crouching yet, so
        // it must not draw the pressed texture.
        assert_eq!(controls.fingers.len(), 1);
        assert!(!controls.pixel_sneak_latched);
        assert_eq!(controls.pixel_icon(Control::Sneak), Some(Icon::Sneak));
        controls.update(1, sneak, false, true);
        assert!(!controls.poll_state().held(Button::RightStick));
        assert_eq!(controls.pixel_icon(Control::Sneak), Some(Icon::Sneak));
        controls.update(2, sneak, true, false);
        controls.update(2, sneak, false, true);
        assert!(controls.poll_state().held(Button::RightStick));
        assert_eq!(controls.pixel_icon(Control::Sneak), Some(Icon::Sneaking));
        controls.set_player_context(false, true, false, false);
        assert!(!controls.poll_state().held(Button::RightStick));
        assert!(!controls.pixel_sneak_latched);
        let down = controls.placement(Control::Sneak).center;
        controls.update(3, down, true, false);
        assert!(controls.poll_state().held(Button::RightStick));
        controls.cancel(3);
        assert!(!controls.poll_state().held(Button::RightStick));
        controls.clear();
        assert_eq!(controls.state(), PadState::default());
    }

    #[test]
    fn pixel_icons_and_vertical_layout_follow_player_state() {
        let mut controls = controls();
        for (flying, swimming, mounted, sneak, up, down) in [
            (false, false, false, false, Icon::Jump, Icon::Sneak),
            (false, false, false, true, Icon::Jump, Icon::Sneaking),
            (true, false, false, false, Icon::FlyUp, Icon::FlyDown),
            (false, true, false, false, Icon::SwimUp, Icon::SwimDown),
            (false, false, true, false, Icon::Jump, Icon::Stand),
        ] {
            controls.set_player_context(flying, swimming, mounted, sneak);
            assert_eq!(controls.pixel_icon(Control::Jump), Some(up));
            assert_eq!(controls.pixel_icon(Control::Sneak), Some(down));
            let jump = controls.placement(Control::Jump);
            let sneak = controls.placement(Control::Sneak);
            if flying || swimming {
                assert_eq!(jump.center[0], sneak.center[0]);
                assert!(jump.center[1] + jump.size / 2.0 < sneak.center[1] - sneak.size / 2.0);
            }
        }
    }

    #[test]
    fn pixel_layout_stays_square_and_inside_phone_and_tablet_surfaces() {
        for (width, height) in [(844, 390), (375, 812), (1194, 834), (768, 1024), (240, 320)] {
            for left in [false, true] {
                for scale in [0.5, 1.0, 2.5] {
                    let mut controls = controls();
                    controls.viewport(width, height);
                    controls.settings.left_handed = left;
                    controls.settings.button_scale = scale;
                    let ground_jump = controls.placement(Control::Jump);
                    for vertical in [false, true] {
                        controls.set_player_context(vertical, false, false, false);
                        assert_eq!(controls.placement(Control::Jump), ground_jump);
                        for control in [
                            Control::Move,
                            Control::Jump,
                            Control::Sneak,
                            Control::Sprint,
                        ] {
                            let [x, y, w, h] = controls.placement(control).rect(controls.aspect());
                            assert!(x >= 0.0 && y >= 0.0 && x + w <= 1.00001 && y + h <= 1.00001);
                            assert!((w * width as f32 - h * height as f32).abs() < 0.001);
                        }
                        controls.set_player_context(false, vertical, false, false);
                        assert_eq!(controls.placement(Control::Jump), ground_jump);
                    }
                }
            }
        }
    }

    #[test]
    fn pixel_action_buttons_keep_independent_targets() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("keymap.json");
        std::fs::write(
            &path,
            r#"{
            "experimentalPixelTouch": true,
            "touchMode": "crosshair",
            "layout": {
                "move": {"x":0.14,"y":0.74,"size":0.28},
                "jump": {"x":0.86,"y":0.78,"size":0.15},
                "sneak": {"x":0.72,"y":0.88,"size":0.09},
                "sprint": {"x":0.30,"y":0.90,"size":0.07},
                "attack": {"x":0.93,"y":0.62,"size":0.13},
                "use": {"x":0.78,"y":0.64,"size":0.12},
                "inventory": {"x":0.76,"y":0.12,"size":0.065},
                "chat": {"x":0.84,"y":0.12,"size":0.065},
                "pause": {"x":0.92,"y":0.12,"size":0.065},
                "keyboard": {"x":0.66,"y":0.12,"size":0.065}
            },
            "hidden": ["settings", "debug", "perspective", "offhand", "shield"]
        }"#,
        )
        .unwrap();
        let mut launcher = layout::Settings::default();
        launcher.apply_launcher_keymap(&path);
        for settings in [layout::Settings::default(), launcher] {
            for (width, height) in [(844, 390), (375, 812), (1194, 834), (768, 1024), (240, 320)] {
                for left in [false, true] {
                    for scale in [0.5, 1.0, 2.5] {
                        for (flying, swimming) in [(false, false), (true, false), (false, true)] {
                            let mut controls = controls();
                            controls.settings = settings.clone();
                            controls.settings.experimental_pixel_touch = true;
                            controls.settings.left_handed = left;
                            controls.settings.button_scale = scale;
                            controls.viewport(width, height);
                            controls.set_player_context(flying, swimming, false, false);
                            for control in [
                                Control::Jump,
                                Control::Sneak,
                                Control::Sprint,
                                Control::Attack,
                                Control::Use,
                            ] {
                                if !controls.visible(control) {
                                    continue;
                                }
                                let point = controls.placement(control).center;
                                assert_eq!(
                                    controls.control_at(point),
                                    Some(control),
                                    "{control:?} at {width}x{height}, scale {scale}, left {left}, flying {flying}, swimming {swimming}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn pixel_context_changes_release_saved_toggle_descent() {
        for (flying, swimming, mounted) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            let mut controls = controls();
            controls
                .settings
                .toggle_buttons
                .push(Control::Sneak as usize);
            controls.set_player_context(flying, swimming, mounted, false);
            let down = controls.placement(Control::Sneak).center;
            controls.update(1, down, true, false);
            controls.update(1, down, false, true);
            assert!(controls.poll_state().held(Button::RightStick));
            controls.set_player_context(false, false, false, false);
            assert!(!controls.poll_state().held(Button::RightStick));
            assert!(!controls.toggled.contains(&(Control::Sneak as usize)));
            let sneak = controls.placement(Control::Sneak).center;
            for id in [2, 3] {
                controls.update(id, sneak, true, false);
                controls.update(id, sneak, false, true);
            }
            assert!(controls.poll_state().held(Button::RightStick));
            for id in [4, 5] {
                controls.update(id, sneak, true, false);
                controls.update(id, sneak, false, true);
            }
            assert!(!controls.poll_state().held(Button::RightStick));
        }
    }

    #[test]
    fn pixel_hiding_and_disabling_follow_the_saved_settings() {
        let mut controls = controls();
        let jump = controls.placement(Control::Jump).center;
        controls.settings.button_visibility[Control::Jump as usize] = layout::HIDDEN;
        assert_ne!(controls.control_at(jump), Some(Control::Jump));
        controls.settings.dynamic_joystick = true;
        controls.settings.mode = Mode::Tap;
        assert!(!controls.dynamic_joystick());
        controls.settings.experimental_pixel_touch = false;
        assert!(controls.dynamic_joystick());
        assert_eq!(controls.settings.mode, Mode::Tap);
    }
    #[test]
    fn bedrock_choices_load_independently_and_select_the_matching_layout() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("keymap.json");
        for joystick in [false, true] {
            for crosshair in [false, true] {
                let movement = if joystick { "joystick" } else { "dpad" };
                let interaction = if crosshair { "crosshair" } else { "tap" };
                std::fs::write(
                    &path,
                    serde_json::json!({
                        "experimentalPixelTouch": true,
                        "bedrockMovement": movement,
                        "bedrockInteraction": interaction,
                        "touchMode": "dpad",
                        "splitControls": true,
                    })
                    .to_string(),
                )
                .unwrap();
                let mut controls = controls();
                controls.settings.apply_launcher_keymap(&path);
                assert_eq!(controls.settings.dpad(), !joystick);
                assert_eq!(controls.settings.crosshair(), crosshair);
                assert_eq!(controls.world_gestures(), !crosshair);
                assert_eq!(
                    controls.settings.layout_mode(),
                    if !joystick {
                        Mode::Dpad
                    } else if crosshair {
                        Mode::Crosshair
                    } else {
                        Mode::Tap
                    }
                );
                assert_eq!(controls.visible(Control::Attack), crosshair);
                controls.settings.save(&path).unwrap();
                assert_eq!(layout::Settings::load(&path), controls.settings);
                controls.settings.experimental_pixel_touch = false;
                assert!(controls.settings.crosshair());
                assert!(controls.settings.dpad());
            }
        }
    }

    #[test]
    fn bedrock_crosshair_world_drags_look_and_taps_do_not_attack() {
        let mut controls = controls();
        controls.settings.bedrock_crosshair = true;
        let point = [0.6, 0.3];
        controls.update(1, point, true, false);
        if let Some((Role::Look { since, .. }, _)) = controls.fingers.get_mut(&1) {
            *since = std::time::Instant::now() - super::super::HOLD_DELAY;
        } else {
            panic!("world finger must steer the camera");
        }
        assert_eq!(controls.poll_state().triggers, [0.0; 2]);
        assert!(!controls.holding);
        assert_ne!(controls.update(1, [0.7, 0.35], false, false), [0.0; 2]);
        controls.update(1, point, false, true);
        assert!(controls.take_tap_with_aim().is_none());
        controls.update(2, point, true, false);
        controls.update(2, point, false, true);
        assert!(controls.take_tap_with_aim().is_none());
    }

    #[test]
    fn bedrock_joystick_keeps_analog_motion_and_its_own_sneak_button() {
        let mut controls = controls();
        controls.settings.bedrock_joystick = true;
        let home = controls.placement(Control::Move);
        controls.update(1, home.center, true, false);
        controls.update(
            1,
            [
                home.center[0] + home.size / controls.aspect() * 0.2,
                home.center[1],
            ],
            false,
            false,
        );
        let left = controls.poll_state().left;
        assert!(left[0] > 0.0 && left[0] < 1.0);
        assert_eq!(left[1], 0.0);
        let sneak = controls.placement(Control::Sneak).center;
        assert_ne!(sneak, home.center);
        controls.update(2, sneak, true, false);
        assert!(controls.poll_state().held(Button::RightStick));
        assert!(!controls.pixel_sneak_latched);
        controls.update(2, sneak, false, true);
        assert!(!controls.poll_state().held(Button::RightStick));
        assert!(controls.state().left[0] > 0.0);
        controls.clear();
        controls.settings.dynamic_joystick = true;
        let point = controls.placement(Control::Move).center;
        assert!(controls.dynamic_joystick());
        controls.update(3, point, true, false);
        assert_eq!(controls.poll_state().left, [0.0; 2]);
        assert_ne!(controls.control_at(point), Some(Control::Move));
    }

    #[test]
    fn bedrock_boat_paddles_combine_and_release_independently() {
        for joystick in [false, true] {
            let mut controls = controls();
            controls.settings.bedrock_joystick = joystick;
            controls.set_player_context(false, true, true, false);
            controls.boat = true;
            let [left, right] = controls.boat_paddles().map(center);
            assert!(!controls.visible(Control::Jump));
            assert!(!controls.visible(Control::Sprint));
            controls.update(1, left, true, false);
            assert_eq!(controls.poll_state().left, [1.0, 0.0]);
            controls.update(2, right, true, false);
            assert_eq!(controls.poll_state().left, [0.0, 1.0]);
            controls.update(1, left, false, true);
            assert_eq!(controls.poll_state().left, [-1.0, 0.0]);
            controls.cancel(2);
            assert_eq!(controls.poll_state().left, [0.0; 2]);
            assert_eq!(controls.pixel_icon(Control::Sneak), Some(Icon::Stand));
        }
    }

    #[test]
    fn bedrock_mount_jump_and_context_action_follow_live_capabilities() {
        let mut controls = controls();
        controls.set_player_context(false, false, true, false);
        assert!(!controls.visible(Control::Jump));
        controls.mount_can_jump = true;
        controls.mount_jump_charge = 0.75;
        assert!(controls.visible(Control::Jump));
        let jump = controls.placement(Control::Jump).center;
        let down = controls.placement(Control::Sneak).center;
        assert!(jump[1] < down[1]);
        controls.update(1, jump, true, false);
        assert!(controls.poll_state().held(Button::South));
        controls.update(1, jump, false, true);
        assert!(!controls.poll_state().held(Button::South));
        assert!(!controls.visible(Control::Use));
        controls.context_use = true;
        assert!(controls.visible(Control::Use));
        controls.settings.button_visibility[Control::Use as usize] = layout::HIDDEN;
        assert!(!controls.visible(Control::Use));
    }

    #[test]
    fn bedrock_toolbar_fits_and_can_restore_the_hidden_hud() {
        for (width, height) in [(844, 390), (375, 812), (1194, 834), (240, 320)] {
            for scale in [0.5, 1.0, 2.5] {
                let mut controls = controls();
                controls.viewport(width, height);
                controls.settings.button_scale = scale;
                // A saved layout still must not put Inventory or Offhand on
                // the experimental top row.
                for control in [Control::Inventory, Control::Offhand] {
                    let mut saved = controls.settings.placement(control);
                    saved.center = [0.5, 0.055];
                    saved.size = 0.06;
                    saved.width = 0.06;
                    controls.settings.layouts[0][control as usize] = saved;
                }
                controls.hud_hidden = true;
                assert!(!controls.visible(Control::Move));
                assert!(!controls.visible(Control::Jump));
                let row = [
                    Control::Pause,
                    Control::Chat,
                    Control::Settings,
                    Control::Debug,
                    Control::Perspective,
                ];
                let mut previous_edge = 0.0;
                for control in row {
                    assert!(controls.visible(control));
                    let p = controls.placement(control);
                    let [x, y, w, h] = p.rect(controls.aspect());
                    assert!(x >= previous_edge && x + w <= 1.0001 && y >= 0.0 && y + h <= 1.0);
                    assert_eq!(controls.control_at(p.center), Some(control));
                    previous_edge = x + w;
                }
                let point = controls.placement(Control::Settings).center;
                controls.update(1, point, true, false);
                assert!(controls.settings_requested);
                controls.update(1, point, false, true);
                assert_eq!(controls.poll_state().triggers, [0.0; 2]);
            }
        }
    }
    #[test]
    fn bedrock_textures_decode_and_every_player_state_draws_its_buttons() {
        let mut atlas = HudAtlas::boot();
        for (name, png) in bedrock::SPRITES {
            let (w, h, pixels) = crate::hud::decode_bytes(png).unwrap();
            assert_eq!(pixels.len(), (w * h * 4) as usize);
            assert!(
                atlas
                    .sprites
                    .insert(
                        (*name).into(),
                        crate::hud::Rect {
                            u0: 0.0,
                            v0: 0.0,
                            u1: 1.0,
                            v1: 1.0,
                            w,
                            h
                        }
                    )
                    .is_none()
            );
        }
        for joystick in [false, true] {
            let mut controls = controls();
            controls.settings.bedrock_joystick = joystick;
            for (flying, swimming, mounted) in [
                (false, false, false),
                (true, false, false),
                (false, true, false),
                (false, false, true),
            ] {
                controls.set_player_context(flying, swimming, mounted, false);
                for control in Control::ALL {
                    if control == Control::Move {
                        continue;
                    }
                    for pressed in [false, true] {
                        let mut batch = HudBatch::scratch([844, 390]);
                        assert!(controls.draw_pixel_button(
                            &mut batch,
                            &atlas,
                            control,
                            [10.0, 10.0, 30.0, 30.0],
                            pressed,
                            false,
                        ));
                        assert!(
                            !batch.vertices.is_empty(),
                            "missing texture for {control:?}"
                        );
                    }
                }
            }
        }
    }
}
