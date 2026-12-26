//! Bound pending terrain work only. The player controls both distances and graphics settings.
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};
use std::cell::Cell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    pub workers: usize,
    pub scale: usize,
    pub meshes: usize,
}

const NORMAL: Budget = Budget {
    workers: usize::MAX, scale: usize::MAX, meshes: 32,
};
const SMALL: Budget = Budget {
    workers: 3, scale: 2, meshes: 16,
};
const TIGHT: Budget = Budget {
    workers: 2, scale: 1, meshes: 8,
};
const CRITICAL: Budget = Budget {
    workers: 1, scale: 1, meshes: 4,
};
const LEVELS: [Budget; 4] = [NORMAL, SMALL, TIGHT, CRITICAL];
static LEVEL: AtomicU8 = AtomicU8::new(0);

pub fn budget() -> Budget {
    LEVELS[(LEVEL.load(Ordering::Relaxed) & 3) as usize]
}

// One atomic snapshot: low two bits are pressure, upper bits are remaining
// half-second recovery steps. Interpolate actual queue sizes, not multipliers.
const STEPS: u8 = 16;
fn limits(state: u8, workers: usize, scale: usize) -> (usize, usize) {
    let level = (state & 3) as usize;
    let remaining = usize::from(state >> 2);
    let capacity = |b: Budget| {
        let n = workers.min(b.workers);
        (n * scale.min(b.scale), n * b.meshes)
    };
    let (jobs, meshes) = capacity(LEVELS[level]);
    if remaining == 0 { return (jobs, meshes); }
    let (old_jobs, old_meshes) = capacity(LEVELS[level + 1]);
    let blend = |old: usize, new: usize| old + (new - old) * (usize::from(STEPS) - remaining) / usize::from(STEPS);
    (blend(old_jobs, jobs), blend(old_meshes, meshes))
}

pub fn queue_limits(workers: usize, scale: usize) -> (usize, usize) {
    limits(LEVEL.load(Ordering::Relaxed), workers, scale)
}

fn transition(state: u8, new: u8) -> u8 {
    let old = state & 3;
    if new > old { return new; }
    let remaining = if new < old { STEPS } else { (state >> 2).saturating_sub(1) };
    new | (remaining << 2)
}

#[test]
fn ramp_respects_pressure_and_worker_limits() {
    for level in 1..=3 {
        let mut state = transition(level, level - 1);
        let mut previous = limits(level, 6, 8);
        assert_eq!(limits(state, 6, 8), previous);
        for _ in 0..STEPS {
            assert_eq!(transition(state, 3), 3);
            state = transition(state, level - 1);
            let now = limits(state, 6, 8);
            assert!(now.0 >= previous.0 && now.1 >= previous.1);
            assert_eq!(limits(state, 1, 1).0, 1);
            previous = now;
        }
        assert_eq!(state, level - 1);
    }
}

fn initial(physical: u64, limit: u64) -> u8 {
    if (1..=3072).contains(&physical) || (1..=1800).contains(&limit) {
        2
    } else if (1..=4096).contains(&physical) || (1..=2800).contains(&limit) {
        1
    } else {
        0
    }
}

fn next(current: u8, available: u64, warning: bool) -> u8 {
    // A zero estimate may mean that iOS can't supply one. UIKit warnings
    // still take priority. Recovery is gated separately below.
    let pressure = match available {
        _ if warning => 3,
        1..=256 => 3,
        257..=512 => 2,
        513..=768 => 1,
        _ => 0,
    };
    current.max(pressure)
}

thread_local! {
    static LAST: Cell<Option<Instant>> = const { Cell::new(None) };
}

#[cfg(target_os = "ios")]
pub fn available_mib() -> u64 {
    unsafe extern "C" {
        fn os_proc_available_memory() -> usize;
    }
    // SAFETY: this libSystem query has no arguments or ownership requirements.
    (unsafe { os_proc_available_memory() } as u64).div_ceil(1 << 20)
}

#[cfg(not(target_os = "ios"))]
fn available_mib() -> u64 { 0 }

#[derive(Default)]
struct Recovery {
    floor: u8,
    stable: Option<(Instant, Instant)>,
}

impl Recovery {
    fn sample(&mut self, current: u8, available: u64, warning: bool, now: Instant) -> u8 {
        let pressure = next(current, available, warning);
        // Hysteresis above the entry thresholds. Never count suspended time,
        // missing samples, or the gap after a UIKit warning as free headroom.
        if warning || current <= self.floor || available < [0, 960, 704, 448][current as usize] {
            self.stable = None;
            return pressure;
        }
        let since = self.stable.filter(|&(_, last)| now.saturating_duration_since(last) <= Duration::from_secs(2))
            .map_or(now, |(start, _)| start);
        if now.saturating_duration_since(since) >= Duration::from_secs(8) {
            self.stable = None;
            return current - 1;
        }
        self.stable = Some((since, now));
        current
    }
}

static RECOVERY: std::sync::Mutex<Recovery> =
    std::sync::Mutex::new(Recovery { floor: 0, stable: None });

#[test]
fn relief_requires_continuous_headroom_and_respects_launch_floor() {
    let mut r = Recovery { floor: 2, stable: None };
    let start = Instant::now();
    let mut level = 3;
    for i in 0..=40 {
        level = r.sample(level, if i == 5 { 0 } else { 1400 }, false, start + Duration::from_secs(i));
        assert_eq!(level, if i < 14 { 3 } else { 2 });
    }
    assert_eq!(r.sample(level, 1500, true, start + Duration::from_secs(41)), 3);
    assert_eq!(r.sample(3, 1500, false, start + Duration::from_secs(90)), 3);
}

pub fn start() {
    let read = |name| std::env::var(name).ok().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let physical = read("NCLR_PHYSICAL_MIB");
    let limit = read("NCLR_LIMIT_MIB");
    let available = available_mib();
    let floor = initial(physical, limit);
    let level = next(floor, available, false);
    let mut recovery = RECOVERY.lock().unwrap_or_else(|e| e.into_inner());
    *recovery = Recovery { floor, stable: None };
    LEVEL.store(level, Ordering::Relaxed);
    LAST.set(None);
    eprintln!("Horizon: iOS terrain: physical={physical} limit={limit} available={available} MiB {:?}", budget());
}

static LAST_WARNING: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);

pub fn recent_warning() -> bool {
    LAST_WARNING.lock().map_or(true, |last| {
        last.is_some_and(|time| time.elapsed() < Duration::from_secs(30))
    })
}

#[cfg(test)]
#[test]
fn repeated_warning_blocks_resolution_probes() {
    poll(true);
    poll(true);
    assert!(recent_warning());
}
/// Streaming reads the new queue budget directly on its next scheduling pass.
pub fn poll(warning: bool) {
    let now = Instant::now();
    if warning {
        if let Ok(mut last) = LAST_WARNING.lock() {
            *last = Some(now);
        }
    }
    if !warning && LAST.get().is_some_and(|t| now.duration_since(t) < Duration::from_millis(500)) {
        return;
    }
    LAST.set(Some(now));
    let available = available_mib();
    let mut recovery = RECOVERY.lock().unwrap_or_else(|e| e.into_inner());
    let state = LEVEL.load(Ordering::Relaxed);
    let old = state & 3;
    let hold = warning || recent_warning();
    let new = if hold {
        recovery.stable = None;
        next(old, available, warning)
    } else {
        recovery.sample(old, available, warning, now)
    };
    if new != old || (state >> 2 != 0 && available >= [960, 704, 448, 0][old as usize] && !hold) {
        LEVEL.store(transition(state, new), Ordering::Relaxed);
    }
    if old == new {
        return;
    }
    eprintln!("Horizon: iOS terrain: available={available} MiB warning={warning} {:?}", budget());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_considers_device_and_process_limit() {
        assert_eq!(initial(0, 0), 0);
        assert_eq!(initial(6144, 4000), 0);
        assert_eq!(initial(4096, 0), 1);
        assert_eq!(initial(3072, 2200), 2);
        assert_eq!(initial(8192, 1700), 2);
        assert_eq!(initial(8192, 2700), 1);
    }

    #[test]
    fn warning_or_pressure_shrinks_without_oscillation() {
        assert_eq!(next(0, 0, false), 0);
        assert_eq!(next(0, 0, true), 3);
        assert_eq!(next(0, 768, false), 1);
        assert_eq!(next(1, 512, false), 2);
        assert_eq!(next(2, 256, false), 3);
        for level in 0..=3 {
            assert_eq!(next(level, 4096, false), level);
            assert_eq!(next(level, 4096, true), 3);
        }
    }

    #[test]
    fn smaller_preferences_and_idle_queues_are_preserved() {
        for b in LEVELS {
            assert_eq!(1.min(b.workers), 1);
            assert_eq!(1.min(b.scale), 1);
        }
    }

    #[test]
    fn delayed_frame_queue_limits() {
        let caps = LEVELS.map(|b| {
            let workers = 6.min(b.workers);
            let scale = 8.min(b.scale);
            (workers * 3 * scale, workers * 4 * scale, workers * b.meshes)
        });
        assert_eq!(caps, [(144,192,192), (18,24,48), (6,8,16), (3,4,4)]);
    }
}
