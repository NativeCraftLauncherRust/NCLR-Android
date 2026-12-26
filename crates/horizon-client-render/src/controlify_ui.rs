//! Controlify artwork shared by the HUD, the radial menu and the controller keyboard.
use crate::hud::{HudAtlas, HudBatch};

macro_rules! sprites {
    ($( $path:literal => $name:literal ),* $(,)?) => {
        &[$((concat!("horizon:gui/controlify/", $name),
            include_bytes!(concat!("controlify_assets/ui/", $path, ".png")))),*]
    };
}

static SPRITES: &[(&str, &[u8])] = sprites![
    "radial_idle" => "radial_idle",
    "radial_selected" => "radial_selected",
    "gesture_tap" => "gesture_tap",
    "gesture_long_press" => "gesture_long_press",
    "gesture_release" => "gesture_release",
    "gesture_long_hold" => "gesture_long_hold",
    "sprites/keyboard/key" => "key",
    "sprites/keyboard/key_pressed" => "key_pressed",
    "sprites/controllers/default" => "device_default",
    "sprites/controllers/xbox" => "device_xbox",
    "sprites/controllers/dualsense" => "device_dualsense",
    "sprites/controllers/dualshock3" => "device_dualshock3",
    "sprites/controllers/dualshock4" => "device_dualshock4",
    "sprites/controllers/switch" => "device_switch",
    "sprites/controllers/steam_deck" => "device_steam_deck",
    "sprites/controllers/steam_controller" => "device_steam_controller",
    "sprites/controllers/psp" => "device_psp",
    "sprites/keyboard_mouse" => "device_keyboard_mouse",
];

pub(crate) fn images() -> impl Iterator<Item = (&'static str, &'static [u8])> {
    SPRITES.iter().copied()
}

pub fn radial_tile(selected: bool) -> &'static str {
    if selected { "horizon:gui/controlify/radial_selected" } else { "horizon:gui/controlify/radial_idle" }
}

/// Draw the original key art at any width. The border sizes come from the two upstream .mcmeta files.
pub fn keyboard_key(batch: &mut HudBatch, atlas: &HudAtlas, [x, y, w, h]: [f32; 4], pressed: bool) -> bool {
    let (name, [left, right, top, bottom]) = if pressed {
        ("horizon:gui/controlify/key_pressed", [2.0, 2.0, 5.0, 2.0])
    } else {
        ("horizon:gui/controlify/key", [1.0, 1.0, 3.0, 3.0])
    };
    let Some(rect) = atlas.sprites.get(name).copied() else { return false };
    let scale = (h / 24.0).min(w / 30.0);
    let xs = [x, x + left * scale, x + w - right * scale, x + w];
    let ys = [y, y + top * scale, y + h - bottom * scale, y + h];
    let us = [0.0, left / 30.0, 1.0 - right / 30.0, 1.0];
    let vs = [0.0, top / 24.0, 1.0 - bottom / 24.0, 1.0];
    let u = |f| rect.u0 + (rect.u1 - rect.u0) * f;
    let v = |f| rect.v0 + (rect.v1 - rect.v0) * f;
    for row in 0..3 {
        for col in 0..3 {
            let mut region = rect;
            region.u0 = u(us[col]);
            region.u1 = u(us[col + 1]);
            region.v0 = v(vs[row]);
            region.v1 = v(vs[row + 1]);
            batch.rect_uv(xs[col], ys[row], xs[col + 1] - xs[col], ys[row + 1] - ys[row], region, u32::MAX);
        }
    }
    true
}
