//! Moved here from the game so mods can name it.
#[allow(unused_imports)]
use crate::*;
/// `InteractionHand`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
// exhaustive: a closed set the game matches without a wildcard
#[derive(horizon_mod_api_macros::Wire)]
pub enum Hand {
    Main,
    Off,
}
impl Hand {
    pub const BOTH: [Hand; 2] = [Hand::Main, Hand::Off];
}

/// A physical first-person arm side of the local player.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, horizon_mod_api_macros::Wire)]
#[non_exhaustive]
pub enum ArmSide {
    /// The arm on the left of the screen.
    Left,
    /// The arm on the right of the screen.
    Right,
}

/// The local player's attack/use input for one client tick
/// (`client_click_input`): what the engine is about to consume, replaceable
/// by a native mod.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
// exhaustive: the game builds it with a literal; mods read it and may build a replacement
#[derive(horizon_mod_api_macros::Wire)]
pub struct ClickInput {
    /// `Clicks::miss_time`: ticks the attack stays idle after a miss (`missTime`).
    pub miss_time: i32,
    /// `Clicks::right_click_delay`: ticks until a held use key acts again (`rightClickDelay`).
    /// Synchronized with `use_delay` when replaced by `client_click_input`.
    pub right_click_delay: i32,
    /// `Game::use_delay`: ticks until the held use button uses again.
    /// Synchronized with `right_click_delay` when replaced by `client_click_input`
    /// (takes precedence if both are changed).
    pub use_delay: u32,
    /// Attack clicks queued for this tick (`keyAttack` presses).
    pub attack_clicks: u32,
    /// Use clicks queued for this tick (`keyUse` presses).
    pub use_clicks: u32,
    /// The attack button is held (`keyAttack.isDown()`).
    pub attack_down: bool,
    /// The use button is held (`keyUse.isDown()`).
    pub use_down: bool,
}

/// A transform of one part of the first-person rig, applied around that part's own
/// vanilla pose: the empty hand's arm or the held item (a stack, or a map's arms and
/// map). Translation is in blocks in the hand's view space (+x right, +y up, -z into
/// the screen), rotation is pitch, yaw and roll in degrees, and `scale` is uniform.
/// The identity (the default) draws the part where vanilla does.
#[derive(Clone, Copy, Debug, PartialEq, horizon_mod_api_macros::Wire)]
#[non_exhaustive]
pub struct PartTransform {
    /// Translation in blocks in the hand's view space.
    pub translation: [f32; 3],
    /// Rotation in degrees: pitch, yaw, roll, in that order.
    pub rotation: [f32; 3],
    /// Uniform scale; 1 leaves the size alone.
    pub scale: f32,
}

impl PartTransform {
    /// The transform that leaves the part where vanilla drew it.
    pub const IDENTITY: Self = Self {
        translation: [0.0; 3],
        rotation: [0.0; 3],
        scale: 1.0,
    };

    /// Whether this transform leaves the part alone.
    pub fn is_identity(&self) -> bool {
        self.translation == [0.0; 3] && self.rotation == [0.0; 3] && self.scale == 1.0
    }
}

impl Default for PartTransform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// One frame of a [`FirstPersonAnimation`]: the arm's and item's transforms at `at`
/// seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct AnimationPose {
    /// Seconds from the animation's start; frames are sampled in order.
    pub at: f32,
    /// The arm's transform at this time.
    pub arm: PartTransform,
    /// The item's transform at this time.
    pub item: PartTransform,
}

impl AnimationPose {
    /// A frame at `at` seconds.
    pub fn new(at: f32, arm: PartTransform, item: PartTransform) -> Self {
        Self { at, arm, item }
    }
}

/// A data-driven first-person animation: poses at times, interpolated linearly between
/// two frames (rotations take the shorter way around). The game does not play it; the mod
/// samples it (its own clock, `HandRender::partial` or a tick count) and writes the two
/// transforms to `render.arm` and `render.item`.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct FirstPersonAnimation {
    frames: Vec<AnimationPose>,
    duration: f32,
}

impl FirstPersonAnimation {
    /// An animation from `frames`, sorted by `at`; none for an empty list, a
    /// non-finite time, or frames that are out of order after sorting duplicates. The
    /// last frame's `at` is the duration.
    pub fn new(mut frames: Vec<AnimationPose>) -> Option<Self> {
        if frames.is_empty()
            || frames
                .iter()
                .any(|frame| !frame.at.is_finite() || frame.at < 0.0)
        {
            return None;
        }
        frames.sort_by(|a, b| a.at.total_cmp(&b.at));
        if frames.windows(2).any(|pair| pair[0].at == pair[1].at) {
            return None;
        }
        let duration = frames.last()?.at;
        Some(Self { frames, duration })
    }

    /// The animation's length in seconds: its last frame's time.
    pub fn duration(&self) -> f32 {
        self.duration
    }

    /// The poses at `time` seconds, clamped to the first and last frame outside them.
    pub fn sample(&self, time: f32) -> (PartTransform, PartTransform) {
        let time = if time.is_finite() { time } else { 0.0 };
        if time <= self.frames[0].at {
            return (self.frames[0].arm, self.frames[0].item);
        }
        for pair in self.frames.windows(2) {
            let (from, to) = (&pair[0], &pair[1]);
            if time <= to.at {
                let span = to.at - from.at;
                let t = if span > 0.0 {
                    ((time - from.at) / span).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                return (
                    lerp_transform(from.arm, to.arm, t),
                    lerp_transform(from.item, to.item, t),
                );
            }
        }
        let last = self.frames.last().expect("checked non-empty");
        (last.arm, last.item)
    }

    /// [`sample`](Self::sample), wrapping `time` into the animation's duration so a
    /// cyclic animation keeps returning to its start. A zero-length animation samples
    /// its only frame.
    pub fn sample_looped(&self, time: f32) -> (PartTransform, PartTransform) {
        if self.duration <= 0.0 || !time.is_finite() {
            return self.sample(0.0);
        }
        self.sample(time.rem_euclid(self.duration))
    }
}

fn lerp_transform(from: PartTransform, to: PartTransform, t: f32) -> PartTransform {
    let lerp = |a: f32, b: f32| a + (b - a) * t;
    let angle = |a: f32, b: f32| {
        let mut delta = (b - a) % 360.0;
        if delta > 180.0 {
            delta -= 360.0;
        } else if delta < -180.0 {
            delta += 360.0;
        }
        a + delta * t
    };
    let mut out = PartTransform::IDENTITY;
    out.translation = [
        lerp(from.translation[0], to.translation[0]),
        lerp(from.translation[1], to.translation[1]),
        lerp(from.translation[2], to.translation[2]),
    ];
    out.rotation = [
        angle(from.rotation[0], to.rotation[0]),
        angle(from.rotation[1], to.rotation[1]),
        angle(from.rotation[2], to.rotation[2]),
    ];
    out.scale = lerp(from.scale, to.scale);
    out
}

#[cfg(test)]
mod animation_tests {
    use super::*;

    fn pose(at: f32, yaw: f32) -> AnimationPose {
        let mut arm = PartTransform::IDENTITY;
        arm.rotation[1] = yaw;
        AnimationPose::new(at, arm, PartTransform::IDENTITY)
    }

    #[test]
    fn an_animation_interpolates_the_shorter_rotation() {
        let animation =
            FirstPersonAnimation::new(vec![pose(0.0, 350.0), pose(1.0, 10.0)]).expect("two frames");
        assert_eq!(animation.duration(), 1.0);
        let (arm, _) = animation.sample(0.5);
        let normalized = arm.rotation[1].rem_euclid(360.0);
        assert!(
            normalized < 1.0e-4 || (360.0 - normalized) < 1.0e-4,
            "350 to 10 passes 0: {arm:?}"
        );
        assert_eq!(animation.sample(-1.0).0.rotation[1], 350.0);
        assert_eq!(animation.sample(2.0).0.rotation[1], 10.0);
    }

    #[test]
    fn a_looped_animation_wraps_its_time() {
        let animation =
            FirstPersonAnimation::new(vec![pose(0.0, 0.0), pose(2.0, 180.0)]).expect("two frames");
        assert_eq!(animation.sample_looped(3.0), animation.sample(1.0));
        assert_eq!(animation.sample_looped(2.0), animation.sample(0.0));
        assert_eq!(animation.sample_looped(f32::NAN), animation.sample(0.0));
    }

    #[test]
    fn bad_frames_are_refused() {
        assert!(FirstPersonAnimation::new(Vec::new()).is_none());
        assert!(FirstPersonAnimation::new(vec![pose(1.0, 0.0), pose(0.0, 0.0)]).is_some());
        assert!(FirstPersonAnimation::new(vec![pose(1.0, 0.0), pose(1.0, 0.0)]).is_none());
        assert!(FirstPersonAnimation::new(vec![pose(f32::NAN, 0.0)]).is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_identity_part_transform_leaves_the_part_alone() {
        assert!(PartTransform::default().is_identity());
        let mut part = PartTransform::IDENTITY;
        part.rotation = [0.0, 90.0, 0.0];
        assert!(!part.is_identity());
        let mut part = PartTransform::IDENTITY;
        part.scale = 0.5;
        assert!(!part.is_identity());
    }
}
