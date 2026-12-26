//! A touch crosshair the player hides still draws the CROSSHAIR attack
//! indicator, at the same centre position as with the sprite (issue #12).
use super::{GuiDraw, crosshair, crosshair_attack};

/// Each draw's sprite and rectangle, ignoring the sprite name's lifetime.
fn shapes(draws: &[GuiDraw]) -> Vec<(&str, [i32; 4])> {
    draws
        .iter()
        .map(|draw| match draw {
            GuiDraw::Sprite {
                sprite, x, y, w, h, ..
            } => (&**sprite, [*x, *y, *w, *h]),
            other => panic!("crosshair draws are sprites, not {other:?}"),
        })
        .collect()
}

#[test]
fn the_indicator_keeps_its_place_without_the_crosshair_sprite() {
    let full = crosshair(854, 480, Some(0.4), false);
    let hidden = crosshair_attack(854, 480, Some(0.4), false);
    assert_eq!(shapes(&full)[0].0, "hud/crosshair");
    assert_eq!(shapes(&hidden), shapes(&full)[1..], "only the sprite goes");
    // Vanilla's gauge sits 16 pixels under the centre of a 15x15 sprite.
    assert_eq!(shapes(&hidden)[0].1, [854 / 2 - 8, 480 / 2 - 7 + 16, 16, 4]);
}

#[test]
fn off_and_hotbar_settings_draw_no_centre_indicator() {
    assert!(crosshair_attack(854, 480, None, false).is_empty());
    assert!(crosshair_attack(854, 480, None, true).is_empty());
}

#[test]
fn the_full_indicator_survives_the_hidden_crosshair() {
    let hidden = crosshair_attack(854, 480, Some(1.0), true);
    assert_eq!(
        shapes(&hidden),
        [(
            "hud/crosshair_attack_indicator_full",
            [854 / 2 - 8, 480 / 2 - 7 + 16, 16, 16],
        )]
    );
}
