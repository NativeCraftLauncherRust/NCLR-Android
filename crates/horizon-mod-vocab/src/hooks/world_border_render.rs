//! The `world_border_render` hook: world border rendering cancellation.

pub trait Hooks {
    /// Before the world border is drawn for a frame. Cancel to skip the world border mesh
    /// and its vignette while leaving terrain and entities untouched.
    #[hook(
        side = "client",
        contract = "cancel",
        out = "canceled",
        neoforge = "none (vanilla WorldBorderRenderer)"
    )]
    fn world_border_render();
}
