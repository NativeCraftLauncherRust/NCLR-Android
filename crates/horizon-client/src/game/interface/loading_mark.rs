// game-module-cfg: feature = "horizon-extras"
//! NCLR uses its atlas icon by default. Keep five fills for mod blend modes.
use horizon_client::level_loading::{LogoFill, logo_layout};
use mod_api::LoadingOverlayStyle;

pub(in crate::game) fn brand(
    style: &mut LoadingOverlayStyle,
    dark: bool,
    w: f32,
    h: f32,
) -> [LogoFill; 5] {
    if !dark {
        style.background = 0xFF10_1818;
    }
    let unit = (logo_layout(w, h).3 / 8).max(1);
    let (cx, cy) = (w as i32 / 2, h as i32 / 2);
    horizon_cosmetics::mark::MARK.map(|(x, y, width, height, color)| {
        let left = cx + (i32::from(x) - 4) * unit;
        let top = cy + (i32::from(y) - 4) * unit;
        ([left, top, i32::from(width) * unit, i32::from(height) * unit], color)
    })
}
