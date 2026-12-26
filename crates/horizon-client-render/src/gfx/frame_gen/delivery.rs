//! Track completed presentations, not frames merely queued for interpolation.
use std::time::{Duration, Instant};

pub(super) const STALE: Duration = Duration::from_millis(150);
const SAMPLE: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(super) struct Delivery {
    pub(super) last: Option<Instant>,
    missed: Option<Instant>,
    streak: u8,
    start: Option<Instant>,
    real: u32,
    extra: u32,
    rates: Option<(f32, f32)>,
}

impl Delivery {
    pub fn missed(&mut self, submitted: Instant) {
        self.missed = Some(submitted);
        self.streak = 0;
    }

    pub fn presented(&mut self, submitted: Instant, now: Instant, generated: bool) {
        if self
            .last
            .is_none_or(|t| now.saturating_duration_since(t) >= STALE)
        {
            self.start = Some(now);
            self.real = 0;
            self.extra = 0;
            self.rates = None;
            self.streak = 0;
        } else {
            self.real += 1;
            self.extra += u32::from(generated);
            let elapsed = now.saturating_duration_since(self.start.unwrap());
            if elapsed >= SAMPLE {
                let dt = elapsed.as_secs_f32();
                self.rates = Some((self.real as f32 / dt, (self.real + self.extra) as f32 / dt));
                self.start = Some(now);
                self.real = 0;
                self.extra = 0;
            }
        }
        self.last = Some(now);
        // A pair already in the queue before a miss cannot re-arm the limiter.
        if generated
            && self.missed.is_none_or(|t| submitted > t)
            && now.saturating_duration_since(submitted) < STALE
        {
            self.streak = self.streak.saturating_add(1);
        } else {
            self.streak = 0;
        }
    }

    pub fn rates(&self, now: Instant) -> Option<(f32, f32)> {
        self.last
            .filter(|t| now.saturating_duration_since(*t) < STALE)?;
        self.rates
    }

    pub fn share(&self, now: Instant) -> Option<f32> {
        self.last?;
        if self.streak < 3 || self.rates(now).is_none() {
            return Some(0.0);
        }
        let (real, output) = self.rates?;
        Some((output / real - 1.0).clamp(0.0, 1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn miss_releases_cap_before_the_next_sample_and_ignores_queued_pairs() {
        let mut d = Delivery::default();
        let start = Instant::now();
        let at = |n| start + Duration::from_millis(n);
        for n in 0..=25 {
            d.presented(at(n * 20), at(n * 20), true);
        }
        assert_eq!(d.rates(at(500)), Some((50., 100.)));
        assert_eq!(d.share(at(500)), Some(1.));
        d.missed(at(510));
        assert_eq!(d.share(at(510)), Some(0.));
        for t in [511, 512, 513] {
            d.presented(at(509), at(t), true);
        }
        assert_eq!(d.share(at(513)), Some(0.));
        d.presented(at(510), at(514), false);
        for t in [540, 560] {
            d.presented(at(t), at(t), true);
        }
        assert_eq!(d.share(at(560)), Some(0.));
        d.presented(at(580), at(580), true);
        assert_eq!(d.share(at(580)), Some(1.));
        assert_eq!(d.share(at(730)), Some(0.));
        assert!(d.rates(at(730)).is_none());
        d.presented(at(750), at(750), true);
        assert_eq!(d.share(at(750)), Some(0.));
    }

    #[test]
    fn no_extra_presentations_count_as_native() {
        let mut d = Delivery::default();
        let start = Instant::now();
        assert_eq!(d.share(start), None);
        for n in 0..=30 {
            let t = start + Duration::from_millis(n * 17);
            d.presented(t, t, false);
        }
        let now = start + Duration::from_millis(510);
        assert_eq!(d.share(now), Some(0.));
        let (real, out) = d.rates(now).unwrap();
        assert_eq!(real, out);
    }
}
