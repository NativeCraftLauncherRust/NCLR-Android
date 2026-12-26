
//! The `screen_render_transform` hook and helpers: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// An open screen is about to be drawn (`Screen`): change where and how large its drawing is.
    /// `screen` is the screen id (`inventory`, `creative`, `paused`…), and `gui_width`/`gui_height`
    /// the scaled GUI size. `scale` multiplies the screen's drawing around the GUI centre and
    /// `offset_x`/`offset_y` then move it, in GUI pixels.
    /// Only the drawing moves: the screen's slots, clicks, hovers and text input stay at vanilla
    /// positions, as with `Scale` in the HUD layers. Client-side.
    #[hook(
        side = "client",
        contract = "listen",
        cancellable = false
    )]
    fn screen_render_transform();
}
