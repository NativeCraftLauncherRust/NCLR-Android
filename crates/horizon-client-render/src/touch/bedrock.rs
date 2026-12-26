//! Original touch textures supplied with the launcher. Packed into the HUD atlas once.
use crate::hud::{HudAtlas, HudBatch, rgba};

pub(crate) const SPRITES: &[(&str, &[u8])] = &[
    (
        "bedrock/01_button_background/large_button",
        include_bytes!("assets/01_button_background/large_button.png"),
    ),
    (
        "bedrock/01_button_background/large_button_pressed",
        include_bytes!("assets/01_button_background/large_button_pressed.png"),
    ),
    (
        "bedrock/02_action_glyphs/attack",
        include_bytes!("assets/02_action_glyphs/attack.png"),
    ),
    (
        "bedrock/02_action_glyphs/attack_pressed",
        include_bytes!("assets/02_action_glyphs/attack_pressed.png"),
    ),
    (
        "bedrock/02_action_glyphs/interact",
        include_bytes!("assets/02_action_glyphs/interact.png"),
    ),
    (
        "bedrock/02_action_glyphs/interact_pressed",
        include_bytes!("assets/02_action_glyphs/interact_pressed.png"),
    ),
    (
        "bedrock/02_action_glyphs/jump",
        include_bytes!("assets/02_action_glyphs/jump.png"),
    ),
    (
        "bedrock/02_action_glyphs/jump_pressed",
        include_bytes!("assets/02_action_glyphs/jump_pressed.png"),
    ),
    (
        "bedrock/02_action_glyphs/sneak",
        include_bytes!("assets/02_action_glyphs/sneak.png"),
    ),
    (
        "bedrock/02_action_glyphs/sneak_pressed",
        include_bytes!("assets/02_action_glyphs/sneak_pressed.png"),
    ),
    (
        "bedrock/02_action_glyphs/sprint",
        include_bytes!("assets/02_action_glyphs/sprint.png"),
    ),
    (
        "bedrock/02_action_glyphs/sprint_pressed",
        include_bytes!("assets/02_action_glyphs/sprint_pressed.png"),
    ),
    (
        "bedrock/03_joystick/joystick_frame",
        include_bytes!("assets/03_joystick/joystick_frame.png"),
    ),
    (
        "bedrock/03_joystick/joystick_knob",
        include_bytes!("assets/03_joystick/joystick_knob.png"),
    ),
    (
        "bedrock/04_dpad/down",
        include_bytes!("assets/04_dpad/down.png"),
    ),
    (
        "bedrock/04_dpad/down_left",
        include_bytes!("assets/04_dpad/down_left.png"),
    ),
    (
        "bedrock/04_dpad/down_left_pressed",
        include_bytes!("assets/04_dpad/down_left_pressed.png"),
    ),
    (
        "bedrock/04_dpad/down_pressed",
        include_bytes!("assets/04_dpad/down_pressed.png"),
    ),
    (
        "bedrock/04_dpad/down_right",
        include_bytes!("assets/04_dpad/down_right.png"),
    ),
    (
        "bedrock/04_dpad/down_right_pressed",
        include_bytes!("assets/04_dpad/down_right_pressed.png"),
    ),
    (
        "bedrock/04_dpad/left",
        include_bytes!("assets/04_dpad/left.png"),
    ),
    (
        "bedrock/04_dpad/left_pressed",
        include_bytes!("assets/04_dpad/left_pressed.png"),
    ),
    (
        "bedrock/04_dpad/right",
        include_bytes!("assets/04_dpad/right.png"),
    ),
    (
        "bedrock/04_dpad/right_pressed",
        include_bytes!("assets/04_dpad/right_pressed.png"),
    ),
    (
        "bedrock/04_dpad/up",
        include_bytes!("assets/04_dpad/up.png"),
    ),
    (
        "bedrock/04_dpad/up_left",
        include_bytes!("assets/04_dpad/up_left.png"),
    ),
    (
        "bedrock/04_dpad/up_left_pressed",
        include_bytes!("assets/04_dpad/up_left_pressed.png"),
    ),
    (
        "bedrock/04_dpad/up_pressed",
        include_bytes!("assets/04_dpad/up_pressed.png"),
    ),
    (
        "bedrock/04_dpad/up_right",
        include_bytes!("assets/04_dpad/up_right.png"),
    ),
    (
        "bedrock/04_dpad/up_right_pressed",
        include_bytes!("assets/04_dpad/up_right_pressed.png"),
    ),
    (
        "bedrock/05_movement_extras/dismount",
        include_bytes!("assets/05_movement_extras/dismount.png"),
    ),
    (
        "bedrock/05_movement_extras/dismount_pressed",
        include_bytes!("assets/05_movement_extras/dismount_pressed.png"),
    ),
    (
        "bedrock/05_movement_extras/flyingascend",
        include_bytes!("assets/05_movement_extras/flyingascend.png"),
    ),
    (
        "bedrock/05_movement_extras/flyingascend_pressed",
        include_bytes!("assets/05_movement_extras/flyingascend_pressed.png"),
    ),
    (
        "bedrock/05_movement_extras/flyingdescend",
        include_bytes!("assets/05_movement_extras/flyingdescend.png"),
    ),
    (
        "bedrock/05_movement_extras/flyingdescend_pressed",
        include_bytes!("assets/05_movement_extras/flyingdescend_pressed.png"),
    ),
    (
        "bedrock/05_movement_extras/jump_dpad",
        include_bytes!("assets/05_movement_extras/jump_dpad.png"),
    ),
    (
        "bedrock/05_movement_extras/jump_dpad_pressed",
        include_bytes!("assets/05_movement_extras/jump_dpad_pressed.png"),
    ),
    (
        "bedrock/05_movement_extras/sneak_dpad",
        include_bytes!("assets/05_movement_extras/sneak_dpad.png"),
    ),
    (
        "bedrock/05_movement_extras/sneak_dpad_pressed",
        include_bytes!("assets/05_movement_extras/sneak_dpad_pressed.png"),
    ),
    (
        "bedrock/05_movement_extras/waterascend",
        include_bytes!("assets/05_movement_extras/waterascend.png"),
    ),
    (
        "bedrock/05_movement_extras/waterascend_pressed",
        include_bytes!("assets/05_movement_extras/waterascend_pressed.png"),
    ),
    (
        "bedrock/05_movement_extras/waterdescend",
        include_bytes!("assets/05_movement_extras/waterdescend.png"),
    ),
    (
        "bedrock/05_movement_extras/waterdescend_pressed",
        include_bytes!("assets/05_movement_extras/waterdescend_pressed.png"),
    ),
    (
        "bedrock/07_ui_misc/more-dots",
        include_bytes!("assets/07_ui_misc/more-dots.png"),
    ),
    (
        "bedrock/native_so/menu_bars_32",
        include_bytes!("assets/native_so/menu_bars_32.png"),
    ),
    (
        "bedrock/native_so/chat_bubble_32",
        include_bytes!("assets/native_so/chat_bubble_32.png"),
    ),
    (
        "bedrock/native_so/perspective",
        include_bytes!("assets/native_so/perspective.png"),
    ),
    (
        "bedrock/native_so/perspective_pressed",
        include_bytes!("assets/native_so/perspective_pressed.png"),
    ),
    (
        "bedrock/native_so/menu",
        include_bytes!("assets/native_so/menu.png"),
    ),
    (
        "bedrock/native_so/menu_pressed",
        include_bytes!("assets/native_so/menu_pressed.png"),
    ),
    (
        "bedrock/native_so/esc",
        include_bytes!("assets/native_so/esc.png"),
    ),
    (
        "bedrock/native_so/esc_pressed",
        include_bytes!("assets/native_so/esc_pressed.png"),
    ),
    (
        "bedrock/native_so/chat",
        include_bytes!("assets/native_so/chat.png"),
    ),
    (
        "bedrock/native_so/chat_pressed",
        include_bytes!("assets/native_so/chat_pressed.png"),
    ),
    (
        "bedrock/native_so/hide_ui",
        include_bytes!("assets/native_so/hide_ui.png"),
    ),
    (
        "bedrock/native_so/hide_ui_pressed",
        include_bytes!("assets/native_so/hide_ui_pressed.png"),
    ),
    (
        "bedrock/native_so/debug",
        include_bytes!("assets/native_so/debug.png"),
    ),
    (
        "bedrock/native_so/debug_pressed",
        include_bytes!("assets/native_so/debug_pressed.png"),
    ),
    (
        "bedrock/starling_open_source/camera",
        include_bytes!("assets/starling_open_source/camera.png"),
    ),
    (
        "bedrock/starling_open_source/camera_pressed",
        include_bytes!("assets/starling_open_source/camera_pressed.png"),
    ),
    (
        "bedrock/starling_open_source/chat",
        include_bytes!("assets/starling_open_source/chat.png"),
    ),
    (
        "bedrock/starling_open_source/chat_pressed",
        include_bytes!("assets/starling_open_source/chat_pressed.png"),
    ),
    (
        "bedrock/native_so/keyboard",
        include_bytes!("assets/native_so/keyboard.png"),
    ),
    (
        "bedrock/native_so/keyboard_pressed",
        include_bytes!("assets/native_so/keyboard_pressed.png"),
    ),
    (
        "bedrock/starling_open_source/custom_shield",
        include_bytes!("assets/starling_open_source/custom_shield.png"),
    ),
    (
        "bedrock/starling_open_source/custom_shield_pressed",
        include_bytes!("assets/starling_open_source/custom_shield_pressed.png"),
    ),
    (
        "bedrock/starling_open_source/debug",
        include_bytes!("assets/starling_open_source/debug.png"),
    ),
    (
        "bedrock/starling_open_source/debug_pressed",
        include_bytes!("assets/starling_open_source/debug_pressed.png"),
    ),
    (
        "bedrock/starling_open_source/offhand",
        include_bytes!("assets/starling_open_source/offhand.png"),
    ),
    (
        "bedrock/starling_open_source/offhand_pressed",
        include_bytes!("assets/starling_open_source/offhand_pressed.png"),
    ),
];

pub(super) fn sprite(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    name: &str,
    bounds: [f32; 4],
    opacity: f32,
) {
    let [x, y, width, height] = bounds;
    batch.sprite_scaled(
        atlas,
        name,
        x,
        y,
        width,
        height,
        rgba(
            255,
            255,
            255,
            (opacity.clamp(0.0, 1.0) * 255.0).round() as u8,
        ),
    );
}

pub(super) fn button(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    name: &str,
    bounds: [f32; 4],
    pressed: bool,
    opacity: f32,
) {
    let held = format!("{name}_pressed");
    let name = if pressed && atlas.sprites.contains_key(&held) {
        &held
    } else {
        name
    };
    sprite(batch, atlas, name, bounds, opacity);
}

pub(super) fn panel(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    bounds: [f32; 4],
    pressed: bool,
    opacity: f32,
) {
    let name = if pressed {
        "bedrock/01_button_background/large_button_pressed"
    } else {
        "bedrock/01_button_background/large_button"
    };
    let Some(rect) = atlas.sprites.get(name).copied() else {
        return;
    };
    let [x, y, width, height] = bounds;
    let border = (height * 3.0 / 22.0).min(width / 3.0);
    let dx = [x, x + border, x + width - border, x + width];
    let dy = [y, y + border, y + height - border, y + height];
    let us = [0.0, 3.0 / 70.0, 67.0 / 70.0, 1.0];
    let vs = [0.0, 3.0 / 22.0, 19.0 / 22.0, 1.0];
    for row in 0..3 {
        for col in 0..3 {
            let mut part = rect;
            part.u0 = rect.u0 + (rect.u1 - rect.u0) * us[col];
            part.u1 = rect.u0 + (rect.u1 - rect.u0) * us[col + 1];
            part.v0 = rect.v0 + (rect.v1 - rect.v0) * vs[row];
            part.v1 = rect.v0 + (rect.v1 - rect.v0) * vs[row + 1];
            batch.rect_uv(
                dx[col],
                dy[row],
                dx[col + 1] - dx[col],
                dy[row + 1] - dy[row],
                part,
                rgba(255, 255, 255, (opacity * 255.0).round() as u8),
            );
        }
    }
}

/// Draw just the original direction glyph, excluding its surrounding button.
pub(super) fn down_glyph(batch: &mut HudBatch, atlas: &HudAtlas, bounds: [f32; 4], opacity: f32) {
    let Some(mut rect) = atlas.sprites.get("bedrock/04_dpad/down").copied() else {
        return;
    };
    let width = rect.u1 - rect.u0;
    let height = rect.v1 - rect.v0;
    rect.u1 = rect.u0 + width * 17.0 / 22.0;
    rect.u0 += width * 5.0 / 22.0;
    rect.v1 = rect.v0 + height * 16.0 / 22.0;
    rect.v0 += height * 7.0 / 22.0;
    let [x, y, w, h] = bounds;
    batch.rect_uv(
        x,
        y,
        w,
        h,
        rect,
        rgba(255, 255, 255, (opacity * 255.0).round() as u8),
    );
}
