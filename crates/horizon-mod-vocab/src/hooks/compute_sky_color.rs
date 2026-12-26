//! The `compute_sky_color` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The RGB colour of the sky this frame, `partial` ticks past the last tick, after the
    /// dimension, biome, weather and time of day have been sampled and before fog and the sky
    /// draw use it. Write `rgb` to tint the sky for this player only, as an ambience mod does.
    /// Only finite components in 0..=1 are accepted; any other write keeps the game's whole
    /// colour. Later listeners see earlier listeners' writes. Asked once a frame while a world
    /// is drawn; title panoramas skip it. It changes the picture only: the dimension, gameplay,
    /// time of day and the server keep their sky. Client-side.
    #[hook(
        side = "client",
        contract = "listen",
        neoforge = "none (Horizon-only; NeoForge has no sky colour event)"
    )]
    fn compute_sky_color();
}
