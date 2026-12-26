//! The `camera_overlay_filter` hook: per-overlay camera HUD cancellation.

pub trait Hooks {
    /// Before one full-screen camera HUD overlay is drawn, once for each overlay active this
    /// frame. `kind` identifies the overlay; `texture` is the overlay's texture path for
    /// `CameraOverlayKind::Equipment` and empty for every other kind. Cancel to skip only this
    /// overlay: the gameplay state that produced it (scoping FOV, portal travel, nausea and a
    /// frozen body) is unchanged. The vignette, equipment overlays, spyglass scope, freezing
    /// outline, portal overlay and nausea effect are each reported separately.
    #[hook(
        side = "client",
        contract = "cancel",
        out = "canceled",
        neoforge = "none (vanilla Hud.extractCameraOverlays)",
        cancellable = true
    )]
    fn camera_overlay_filter();
}
