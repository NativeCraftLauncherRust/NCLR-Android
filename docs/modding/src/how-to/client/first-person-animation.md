# First-person animation

`render_hand` (contract version 2) gives the local player's frame and two per-part
transforms: `render.arm` for the empty hand's arm and `render.item` for the held item or
map, each applied after the whole-hand pose and around the part's vanilla pose.

`mod_api` also has a small data-driven player for those two parts:
`FirstPersonAnimation::new(frames)` takes `AnimationPose`s (time in seconds plus the arm
and item `PartTransform`s), sorts them, and `sample(time)`/`sample_looped(time)`
interpolates linearly, taking rotations the shorter way around. The game does not play
it: the mod owns the clock (its own timer, a tick count, or `render.partial` for the
frame) and writes the sampled parts to `render.arm` and `render.item`.

{{#include ../../../examples/src/first_person_animation.rs:animation}}

Frames must have finite, non-negative times and no two the same; an empty list answers
`None`. A time outside the animation clamps to the first or last frame, and
`sample_looped` wraps it into `duration()`.
