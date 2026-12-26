//! The `view_bobbing` hook: the first-person walking bob switch and strength.

pub trait Hooks {
    /// Before the walking view-bobbing matrix is built for a frame. `bob_view` starts at the
    /// player's View Bobbing option (`false` when it is off); `strength` starts at `1.0` and
    /// scales the bob's translation and roll. Set `bob_view` to enable or disable the bob
    /// regardless of the option; a non-finite or negative `strength` is treated as `0.0`.
    /// The hurt tilt (`hurt_camera`), free-camera roll and mod `camera_shake` are separate.
    #[hook(
        side = "client",
        contract = "listen",
        neoforge = "none (vanilla GameRenderer.bobView / Options.bobView)"
    )]
    fn view_bobbing();
}
