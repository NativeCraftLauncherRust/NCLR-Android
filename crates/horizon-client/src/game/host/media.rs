//! Lazy HTTPS audio streaming. Ordinary HTTP uses the shared native HTTP pool.
#[path = "media_analysis.rs"]
mod media_analysis;
use crate::game::Game;
use mod_api::{AudioAnalysis, AudioStatus};
use std::collections::HashMap;
use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// The id the mixer books streamed audio under.
// A slash cannot occur in a user mod ID. Keep voice chat and music distinct.
const MEDIA_MOD: &str = "nclr/media";
const MAX_STREAMS: usize = 4;
static DECODERS: AtomicUsize = AtomicUsize::new(0);
struct DecoderPermit;
impl Drop for DecoderPermit {
    fn drop(&mut self) {
        DECODERS.fetch_sub(1, Ordering::Relaxed);
    }
}
/// How much decoded audio the host keeps queued in the mixer, in seconds.
const AUDIO_AHEAD: f64 = 2.0;
/// The most the host downloads for one stream.
const AUDIO_DOWNLOAD_LIMIT: u64 = 64 << 20;

fn environment_proxy() -> Option<ureq::Proxy> {
    [
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "ALL_PROXY",
        "all_proxy",
    ]
    .iter()
    .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()))
    .and_then(|url| ureq::Proxy::new(&url).ok())
}

fn agent(timeout: Duration) -> ureq::Agent {
    let builder = ureq::AgentBuilder::new()
        .https_only(true)
        .timeout(timeout)
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0 Safari/537.36");
    match environment_proxy() {
        Some(proxy) => builder.proxy(proxy).build(),
        None => builder.build(),
    }
}
/// One opened audio stream: decoded mono samples, how far they have been queued, and the
/// state the mod polls.
struct AudioTrack {
    samples: Arc<Mutex<Vec<f32>>>,
    offset: Arc<AtomicUsize>,
    rate: Arc<AtomicU32>,
    finished: Arc<AtomicBool>,
    error: Arc<Mutex<String>>,
}

struct AudioBook {
    tracks: Mutex<HashMap<u64, AudioTrack>>,
    next: AtomicU64,
}

fn audio_paused() -> &'static Mutex<std::collections::HashSet<u64>> {
    static PAUSED: OnceLock<Mutex<std::collections::HashSet<u64>>> = OnceLock::new();
    PAUSED.get_or_init(|| Mutex::new(std::collections::HashSet::new()))
}

fn audio_analysis_previous() -> &'static Mutex<HashMap<u64, (f64, Vec<f32>)>> {
    static PREVIOUS: OnceLock<Mutex<HashMap<u64, (f64, Vec<f32>)>>> = OnceLock::new();
    PREVIOUS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn audio_book() -> &'static AudioBook {
    static BOOK: OnceLock<AudioBook> = OnceLock::new();
    BOOK.get_or_init(|| AudioBook {
        tracks: Mutex::new(HashMap::new()),
        next: AtomicU64::new(1),
    })
}

impl Game<'_> {
    pub(crate) fn media_nonce(&self) -> Option<Vec<u8>> {
        let mut bytes = vec![0; 16];
        getrandom::fill(&mut bytes).ok()?;
        Some(bytes)
    }

    pub(crate) fn media_local_minutes(&self) -> u32 {
        use chrono::Timelike;
        let now = chrono::Local::now();
        now.hour() * 60 + now.minute()
    }

    pub(crate) fn audio_open(&mut self, url: String) -> u64 {
        let book = audio_book();
        let handle = book.next.fetch_add(1, Ordering::Relaxed);
        let track = AudioTrack {
            samples: Arc::new(Mutex::new(Vec::new())),
            offset: Arc::new(AtomicUsize::new(0)),
            rate: Arc::new(AtomicU32::new(0)),
            finished: Arc::new(AtomicBool::new(false)),
            error: Arc::new(Mutex::new(String::new())),
        };
        let samples = Arc::clone(&track.samples);
        let rate = Arc::clone(&track.rate);
        let finished = Arc::clone(&track.finished);
        let error = Arc::clone(&track.error);
        {
            let Ok(mut tracks) = book.tracks.lock() else { return 0; };
            if tracks.len() >= MAX_STREAMS || DECODERS.load(Ordering::Relaxed) >= MAX_STREAMS {
                return 0;
            }
            DECODERS.fetch_add(1, Ordering::Relaxed);
            tracks.insert(handle, track);
        }
        // A stopped stream can still be downloading. Hold its permit until the worker exits.
        let permit = DecoderPermit;
        let worker = std::thread::Builder::new()
            .name(format!("mod-media-audio-{handle}"))
            .spawn(move || {
                let _permit = permit;
                let downloaded = if url.starts_with("https://") {
                    let agent = agent(Duration::from_secs(60));
                    match agent
                        .get(&url)
                        .set("Referer", "https://music.163.com/")
                        .call()
                    {
                        Ok(response) => {
                            let mut bytes = Vec::new();
                            response
                                .into_reader()
                                .take(AUDIO_DOWNLOAD_LIMIT)
                                .read_to_end(&mut bytes)
                                .map(|_| bytes)
                                .map_err(|error| error.to_string())
                        }
                        Err(error) => Err(error.to_string()),
                    }
                } else {
                    Err("only https:// URLs are allowed".to_owned())
                };
                if Arc::strong_count(&samples) == 1 { return; }
                match downloaded {
                    Ok(bytes) => match horizon_client_render::audio::decode_audio(bytes) {
                        Ok((decoded_rate, mono)) => {
                            rate.store(decoded_rate, Ordering::Relaxed);
                            if let Ok(mut samples) = samples.lock() {
                                *samples = mono;
                            }
                        }
                        Err(message) => {
                            if let Ok(mut error) = error.lock() {
                                *error = message;
                            }
                        }
                    },
                    Err(message) => {
                        if let Ok(mut error) = error.lock() {
                            *error = message;
                        }
                    }
                }
                finished.store(true, Ordering::Relaxed);
            });
        if worker.is_err() {
            if let Ok(mut tracks) = book.tracks.lock() { tracks.remove(&handle); }
            return 0;
        }
        handle
    }

    pub(crate) fn audio_poll(&mut self, handle: u64) -> Option<AudioStatus> {
        let (samples, offset, rate, finished, error) = {
            let tracks = audio_book().tracks.lock().ok()?;
            let track = tracks.get(&handle)?;
            (
                Arc::clone(&track.samples),
                Arc::clone(&track.offset),
                Arc::clone(&track.rate),
                Arc::clone(&track.finished),
                Arc::clone(&track.error),
            )
        };
        let rate_value = rate.load(Ordering::Relaxed);
        let paused = audio_paused()
            .lock()
            .ok()
            .is_some_and(|paused| paused.contains(&handle));
        let mut waiting = self
            .audio
            .mod_audio_position(MEDIA_MOD, handle as u128)
            .map_or(0.0, |(_, waiting)| waiting);
        if rate_value > 0 && !paused {
            loop {
                if waiting >= AUDIO_AHEAD {
                    break;
                }
                let start = offset.load(Ordering::Relaxed);
                let Ok(guard) = samples.lock() else { break };
                if start >= guard.len() {
                    break;
                }
                let available = ((AUDIO_AHEAD - waiting) * f64::from(rate_value)).floor() as usize;
                let take = (guard.len() - start)
                    .min(rate_value as usize)
                    .min(available);
                if take == 0 {
                    break;
                }
                let chunk = guard[start..start + take].to_vec();
                drop(guard);
                if !self
                    .audio
                    .push_media_audio(MEDIA_MOD, handle as u128, &chunk, rate_value)
                {
                    break;
                }
                offset.store(start + take, Ordering::Relaxed);
                waiting += take as f64 / f64::from(rate_value);
            }
        }
        let (played, queued) = self
            .audio
            .mod_audio_position(MEDIA_MOD, handle as u128)
            .unwrap_or((0.0, 0.0));
        let length = samples.lock().map(|samples| samples.len()).unwrap_or(0);
        let all_queued = offset.load(Ordering::Relaxed) >= length && length > 0;
        let message = error.lock().map(|error| error.clone()).unwrap_or_default();
        let done = if message.is_empty() {
            finished.load(Ordering::Relaxed) && all_queued && queued == 0.0
        } else {
            finished.load(Ordering::Relaxed)
        };
        Some(AudioStatus {
            played_ms: (played * 1000.0) as u64,
            queued_ms: (queued * 1000.0) as u64,
            finished: done,
            error: message,
        })
    }

    pub(crate) fn audio_analyze(&mut self, handle: u64) -> Option<AudioAnalysis> {
        const WINDOW: usize = 1024;
        const BANDS: usize = 16;
        let book = audio_book();
        let tracks = book.tracks.lock().ok()?;
        let track = tracks.get(&handle)?;
        let rate = track.rate.load(Ordering::Relaxed);
        if rate == 0 {
            return None;
        }
        let played = self.audio.mod_audio_position(MEDIA_MOD, handle as u128)?.0;
        // Center the analysis window on the playback head so the lookahead does not
        // include audio the listener has not heard yet.
        let cursor = (played * f64::from(rate)).floor() as usize;
        let start = cursor.saturating_sub(WINDOW / 2);
        let samples = track.samples.lock().ok()?;
        if samples.is_empty() {
            return None;
        }
        let start = start.min(samples.len());
        let end = start.saturating_add(WINDOW).min(samples.len());
        if end <= start {
            return None;
        }
        let frame = &samples[start..end];
        let mut windowed = vec![0.0f32; WINDOW];
        let mut square_sum = 0.0;
        let mut sample_count = 0usize;
        for (index, sample) in frame.iter().enumerate() {
            square_sum += f64::from(*sample) * f64::from(*sample);
            sample_count += 1;
            let hann = 0.5 - 0.5 * (std::f32::consts::TAU * index as f32 / WINDOW as f32).cos();
            windowed[index] = sample * hann;
        }
        let rms = (square_sum / sample_count as f64).sqrt() as f32;
        let mut real: Vec<f64> = windowed.iter().map(|sample| f64::from(*sample)).collect();
        let mut imaginary = vec![0.0f64; real.len()];
        media_analysis::fft(&mut real, &mut imaginary);
        let mut spectrum = vec![0.0; BANDS];
        let min_log_hz = 40.0f64.log2();
        let max_log_hz = (f64::from(rate) * 0.5).log2();
        for bin in 1..real.len() / 2 {
            let hz = bin as f64 * f64::from(rate) / real.len() as f64;
            let normalized = ((hz.max(40.0).log2() - min_log_hz) / (max_log_hz - min_log_hz))
                .clamp(0.0, 0.999_999);
            let band = (normalized * BANDS as f64) as usize;
            spectrum[band] +=
                (real[bin] * real[bin] + imaginary[bin] * imaginary[bin]).sqrt() as f32;
        }
        for energy in &mut spectrum {
            let mean_magnitude = *energy / (real.len() / 2) as f32;
            *energy = (mean_magnitude * 8.0).ln_1p().clamp(0.0, 1.0);
        }
        let mut previous = audio_analysis_previous().lock().ok()?;
        let beat_strength = previous
            .remove(&handle)
            .map_or(0.0, |(prior_position, prior)| {
                if played <= prior_position || played - prior_position > 0.25 {
                    return 0.0;
                }
                spectrum
                    .iter()
                    .zip(prior.iter())
                    .map(|(now, old)| (now - old).max(0.0))
                    .sum::<f32>()
            });
        previous.insert(handle, (played, spectrum.clone()));
        Some(AudioAnalysis {
            rms,
            spectrum,
            beat_strength,
        })
    }

    pub(crate) fn audio_seek(&mut self, handle: u64, position_ms: u64) -> bool {
        let book = audio_book();
        let Ok(tracks) = book.tracks.lock() else {
            return false;
        };
        let Some(track) = tracks.get(&handle) else {
            return false;
        };
        let samples = Arc::clone(&track.samples);
        let rate = track.rate.load(Ordering::Relaxed);
        if rate == 0 {
            return false;
        }
        let Ok(samples) = samples.lock() else {
            return false;
        };
        let offset =
            ((position_ms as u128 * rate as u128) / 1000).min(samples.len() as u128) as usize;
        let position_ms = (offset as u128 * 1000 / rate as u128) as u64;
        if !self
            .audio
            .seek_media_audio(MEDIA_MOD, handle as u128, position_ms as f64 / 1000.0)
        {
            return false;
        }
        track.offset.store(offset, Ordering::Relaxed);
        if let Ok(mut paused) = audio_paused().lock() {
            paused.remove(&handle);
        }
        if let Ok(mut previous) = audio_analysis_previous().lock() {
            previous.remove(&handle);
        }
        true
    }

    pub(crate) fn audio_pause(&mut self, handle: u64, paused: bool) -> bool {
        let Ok(tracks) = audio_book().tracks.lock() else {
            return false;
        };
        if !tracks.contains_key(&handle) {
            return false;
        }
        let Ok(mut paused_handles) = audio_paused().lock() else {
            return false;
        };
        if paused_handles.contains(&handle) == paused {
            return true;
        }
        // Before the first poll queues decoded audio, the host alone owns the pause state.
        // Once a mixer source exists, pausing freezes its queue and resampling cursor together.
        if self
            .audio
            .mod_audio_position(MEDIA_MOD, handle as u128)
            .is_some()
            && !self
                .audio
                .pause_media_audio(MEDIA_MOD, handle as u128, paused)
        {
            return false;
        }
        if paused {
            paused_handles.insert(handle);
        } else {
            paused_handles.remove(&handle);
        }
        if let Ok(mut previous) = audio_analysis_previous().lock() {
            previous.remove(&handle);
        }
        true
    }

    pub(crate) fn audio_volume(&mut self, handle: u64, volume: f32) {
        self.audio
            .set_media_volume(MEDIA_MOD, handle as u128, volume);
    }

    pub(crate) fn audio_stop(&mut self, handle: u64) {
        self.audio.stop_voice(MEDIA_MOD, handle as u128);
        if let Ok(mut previous) = audio_analysis_previous().lock() {
            previous.remove(&handle);
        }
        if let Ok(mut paused) = audio_paused().lock() {
            paused.remove(&handle);
        }
        if let Ok(mut tracks) = audio_book().tracks.lock() {
            tracks.remove(&handle);
        }
    }
}
