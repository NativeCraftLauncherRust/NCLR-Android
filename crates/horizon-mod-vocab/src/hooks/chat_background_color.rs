
//! The `chat_background_color` hook and helpers: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The in-game chat's line backgrounds are about to be drawn: change their colour or opacity.
    /// `opacity` starts at the Options text background opacity (0..=1) and multiplies each line's
    /// fade too; `color` is an RGB `0xRRGGBB` used only when `custom_color` is set true (the
    /// default background is black). Asked once a frame the chat draws. Client-side.
    #[hook(
        side = "client",
        contract = "listen",
        cancellable = false
    )]
    fn chat_background_color();
}
