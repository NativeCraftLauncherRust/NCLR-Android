//! Stream status and spectrum analysis for client audio.
/// Playback analysis measured from decoded PCM near the current stream position.
#[derive(Clone, Debug, Default, PartialEq, horizon_mod_api_macros::Wire)]
pub struct AudioAnalysis {
    /// RMS amplitude of the analysis window, from 0 to 1.
    pub rms: f32,
    /// Normalized logarithmic low-to-high frequency band energies, each from 0 to 1.
    pub spectrum: Vec<f32>,
    /// Positive spectral flux from the previous poll, clamped to 0..=16. It is a transient
    /// strength measure, not a detected BPM or musical beat grid.
    pub beat_strength: f32,
}

/// A queued audio stream's state, as `audio_poll` reports it.
#[derive(Clone, Debug, Default, PartialEq, Eq, horizon_mod_api_macros::Wire)]
pub struct AudioStatus {
    /// Seconds of audio played since the stream opened, in milliseconds: the clock a lyric
    /// line should follow.
    pub played_ms: u64,
    /// Audio decoded and still waiting to play, in milliseconds.
    pub queued_ms: u64,
    /// The whole stream has been played (or stopped).
    pub finished: bool,
    /// Why the stream could not be opened or decoded; empty while it is fine.
    pub error: String,
}
