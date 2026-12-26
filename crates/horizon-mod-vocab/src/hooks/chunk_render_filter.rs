//! The `chunk_render_filter` hook: per chunk-column terrain render cancellation.

pub trait Hooks {
    /// Before a loaded chunk column is drawn this frame, with its chunk coordinates
    /// `chunk_x`/`chunk_z`. Cancel to omit that column's terrain and LOD geometry from this
    /// frame's solid, translucent, shadow and distant draws. The chunk stays loaded and
    /// simulated; only its terrain rendering is skipped.
    #[hook(
        side = "client",
        contract = "cancel",
        out = "canceled",
        neoforge = "none (vanilla LevelRenderer visible sections)"
    )]
    fn chunk_render_filter();
}
