//! The `chunk_save_filter` hook: per-chunk save cancellation.

pub trait Hooks {
    /// Before a modified chunk is written to disk, whether by an autosave, an unload, an
    /// explicit save or the save-on-exit path. `dimension` is the level's dimension id and
    /// `chunk_x`/`chunk_z` identify the chunk. Cancel to skip writing that chunk this time:
    /// its dirty mark stays in memory so it can still be saved later (or not at all while
    /// every save is cancelled).
    #[hook(
        side = "both",
        contract = "cancel",
        out = "canceled",
        host = "read",
        neoforge = "none (vanilla ChunkMap.save)",
        cancellable = true
    )]
    fn chunk_save_filter();
}
