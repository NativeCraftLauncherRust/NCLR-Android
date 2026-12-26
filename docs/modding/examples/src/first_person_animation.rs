//! A data-driven first-person animation: sample it and write the two parts (issue #38).
// ANCHOR: animation
use mod_api::{AnimationPose, FirstPersonAnimation, HandRender, PartTransform};

/// Samples `animation` at `time` seconds (looping) and hands the parts to the game.
pub fn apply(render: &mut HandRender<'_>, animation: &FirstPersonAnimation, time: f32) {
    let (arm, item) = animation.sample_looped(time);
    render.arm = arm;
    render.item = item;
}

/// A one second wave: the arm rolls down, up and back.
pub fn wave() -> Option<FirstPersonAnimation> {
    let mut down = PartTransform::IDENTITY;
    down.rotation[2] = -20.0;
    let mut up = PartTransform::IDENTITY;
    up.rotation[2] = 20.0;
    FirstPersonAnimation::new(vec![
        AnimationPose::new(0.0, down, PartTransform::IDENTITY),
        AnimationPose::new(0.5, up, PartTransform::IDENTITY),
        AnimationPose::new(1.0, down, PartTransform::IDENTITY),
    ])
}
// ANCHOR_END
