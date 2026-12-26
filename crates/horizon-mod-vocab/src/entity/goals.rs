//! Custom mob goals: code a mod attaches to one entity
//! type at startup, asked at every `Mob` construction, spawning or loading, the
//! moment vanilla's `registerGoals` fan-out ends. A mod's goals join the two
//! selectors as vanilla's own do — same priorities, same flag locks, same
//! interruption — and tick inside the mob's own AI step.
//!
//! ```no_run
//! # use mod_api::{
//! #     EntityPart, Goal, GoalContext, GoalFlags, GoalRegistrar, Hooks, Registrar,
//! #     RegistrationContext, RandomSource,
//! # };
//! # use std::sync::atomic::{AtomicU32, Ordering};
//! #[derive(Default)]
//! struct Mod;
//! # #[allow(unused)]
//! struct ZombieGoals;
//! #[mod_api::horizon_part]
//! impl EntityPart for ZombieGoals {
//!     fn register_goals(&self, goals: &mut GoalRegistrar<'_>) {
//!         goals.add_goal(7, Stare::default());
//!     }
//! }
//!
//! /// `LookAtPlayerGoal` in miniature: watch a fixed spot for a while.
//! struct Stare { ticks: u32 }
//! impl Default for Stare {
//!     fn default() -> Self {
//!         Self { ticks: 0 }
//!     }
//! }
//! impl Goal for Stare {
//!     fn flags(&self) -> GoalFlags {
//!         GoalFlags::LOOK
//!     }
//!     fn name(&self) -> &'static str {
//!         "Stare"
//!     }
//!     fn can_use(&mut self, cx: &mut GoalContext<'_>) -> bool {
//!         cx.random().next_int_bound(40).unwrap_or(0) == 0
//!     }
//!     fn start(&mut self, cx: &mut GoalContext<'_>) {
//!         self.ticks = 20 + cx.random().next_int_bound(40).unwrap_or(0) as u32;
//!     }
//!     fn tick(&mut self, cx: &mut GoalContext<'_>) {
//!         self.ticks -= 1;
//!         cx.look_at(cx.mob().entity().position(cx.host()).map_or(
//!             [0.0; 3],
//!             |p| [p[0] + 8.0, p[1], p[2]],
//!         ));
//!     }
//!     fn can_continue(&mut self, _cx: &mut GoalContext<'_>) -> bool {
//!         self.ticks > 0
//!     }
//! }
//!
//! #[mod_api::horizon_mod]
//! impl Hooks for Mod {
//!     fn register(&self, r: &mut dyn Registrar, _cx: &RegistrationContext) {
//!         r.entity_part("minecraft:zombie", ZombieGoals);
//!     }
//! }
//! ```
use crate::{Host, LegacyRandom, LivingRef, MobRef, MoveToPathError, PathNode};

/// The MOVE, LOOK, JUMP and TARGET bits a [`Goal`] claims, as vanilla's
/// `Goal.Flag` set does: at most one goal holding each flag runs at a time, and
/// a goal's flags are what a higher priority interrupts.
// exhaustive: its field is private, so mods cannot build or destructure it
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, horizon_mod_api_macros::Wire)]
pub struct GoalFlags(u8);
impl GoalFlags {
    /// The empty set: a goal no other goal competes with.
    pub const NONE: Self = Self(0);
    /// `Goal.Flag.MOVE`: the goal drives the mob's navigation.
    pub const MOVE: Self = Self(1);
    /// `Goal.Flag.LOOK`: the goal drives the mob's head.
    pub const LOOK: Self = Self(2);
    /// `Goal.Flag.JUMP`: the goal drives the mob's jump control.
    pub const JUMP: Self = Self(4);
    /// `Goal.Flag.TARGET`: the goal drives the mob's attack target.
    pub const TARGET: Self = Self(8);
    /// Both sets at once.
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
    /// Whether `self` holds every flag of `other`.
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
    // hidden: the engine's own selector wants the raw bits.
    #[doc(hidden)]
    pub const fn bits(self) -> u8 {
        self.0
    }
}

/// A mod's own mob goal, run by the mob's goal selector beside vanilla's: the
/// same priorities and interruption, its state its own (one object per mob,
/// built in [`crate::EntityPart::register_goals`] at every `Mob` construction, so a
/// mob loaded from a chunk gets fresh goals and nothing of them is saved).
///
/// The draws a goal makes come from [`GoalContext::random`], the mob's own
/// random, so its stream keeps vanilla's shape. A goal that needs memory
/// across saves keeps it in attachments, as vanilla keeps none either.
pub trait Goal: Send + Sync + 'static {
    /// The flags the goal claims while it runs.
    fn flags(&self) -> GoalFlags;
    /// `Goal.canUse`: whether the goal may start now.
    fn can_use(&mut self, cx: &mut GoalContext<'_>) -> bool;
    /// `Goal.canContinueToUse`: whether a running goal keeps running. Defaults
    /// to `can_use`.
    fn can_continue(&mut self, cx: &mut GoalContext<'_>) -> bool {
        self.can_use(cx)
    }
    /// `Goal.start`: the goal began running.
    fn start(&mut self, _cx: &mut GoalContext<'_>) {}
    /// `Goal.stop`: the goal stopped, replaced or done.
    fn stop(&mut self, _cx: &mut GoalContext<'_>) {}
    /// `Goal.tick`: the goal's every-other-tick (or, with
    /// [`requires_update_every_tick`](Goal::requires_update_every_tick), every
    /// tick) step while it runs.
    fn tick(&mut self, _cx: &mut GoalContext<'_>) {}
    /// `Goal.requiresUpdateEveryTick`: tick every tick, not at vanilla's
    /// reduced cadence.
    fn requires_update_every_tick(&self) -> bool {
        false
    }
    /// `Goal.isInterruptable`: false keeps a lower-priority goal from replacing
    /// this one (the flags it holds stay locked until it ends).
    fn is_interruptable(&self) -> bool {
        true
    }
    /// The goal's name for debugging (`Goal.toString`).
    fn name(&self) -> &'static str {
        std::any::type_name::<Self>()
            .rsplit("::")
            .next()
            .unwrap_or("Goal")
    }
}

// no wire: borrowed host or registrar backend; access stays scoped to the owning call.
/// What the game hands an [`crate::EntityPart`]: the two selectors of the mob being
/// built, as vanilla's `registerGoals` fills them.
// exhaustive: its fields are private, so mods cannot build or destructure it
pub struct GoalRegistrar<'a> {
    inner: &'a mut dyn GoalRegistrarBackend,
}
impl<'a> GoalRegistrar<'a> {
    // hidden: a game-side helper, not part of the mod surface
    #[doc(hidden)]
    pub fn new(inner: &'a mut dyn GoalRegistrarBackend) -> Self {
        Self { inner }
    }
    /// `GoalSelector.addGoal(priority, goal)` on the mob's goal selector.
    pub fn add_goal<P: Goal>(&mut self, priority: i32, goal: P) {
        self.inner.add_goal(priority, Box::new(goal));
    }
    /// `GoalSelector.addGoal` on the mob's target selector: the
    /// nearest-hurt-target kinds, as vanilla's second selector holds them.
    pub fn add_target_goal<P: Goal>(&mut self, priority: i32, goal: P) {
        self.inner.add_target_goal(priority, Box::new(goal));
    }
    /// The mob being built, as far as construction goes: its entity type, the
    /// datum vanilla's per-species `registerGoals` branches on.
    pub fn mob(&self) -> RegistrarMob<'_> {
        RegistrarMob {
            id: self.inner.mob_id(),
        }
    }
}

// no wire: borrowed call-scoped view; transport uses owned snapshots rather than serializing references.
/// The entity a [`GoalRegistrar`] is building goals for, at construction: its
/// type id, the datum vanilla's per-species `registerGoals` branches on.
// exhaustive: its fields are private, so mods cannot build or destructure it
pub struct RegistrarMob<'a> {
    id: &'a str,
}
impl<'a> RegistrarMob<'a> {
    // hidden: a game-side helper, not part of the mod surface
    #[doc(hidden)]
    pub fn new(id: &'a str) -> Self {
        Self { id }
    }
    /// The entity type's id (`minecraft:zombie`).
    pub fn id(&self) -> &str {
        self.id
    }
}

// hidden: a game-side helper, not part of the mod surface
#[doc(hidden)]
pub trait GoalRegistrarBackend {
    /// `GoalRegistrar::add_goal`, the built goal boxed.
    fn add_goal(&mut self, priority: i32, goal: Box<dyn Goal>);
    /// `GoalRegistrar::add_target_goal`, the built goal boxed.
    fn add_target_goal(&mut self, priority: i32, goal: Box<dyn Goal>);
    /// The entity type id of the mob being built.
    fn mob_id(&self) -> &str;
}

// no wire: borrowed host or registrar backend; access stays scoped to the owning call.
/// What a [`Goal`] runs with: its mob, the world read view of the mob's tick,
/// the mob's own random, and the writes a goal makes to its own mob.
///
/// Reads through [`host`](GoalContext::host) answer the ticking mob itself
/// directly; every other entity answers from the tick's snapshot — a
/// `getEntities` of the moment the mob list was taken out — so a read the
/// snapshot does not carry answers `None` (the mob's gear, its effects), and
/// writes to other entities are not part of a goal at all. The level's own
/// reads work as anywhere else.
// exhaustive: its fields are private, so mods cannot build or destructure it
pub struct GoalContext<'a> {
    inner: &'a mut dyn GoalCxBackend,
}
impl<'a> GoalContext<'a> {
    // hidden: a game-side helper, not part of the mod surface
    #[doc(hidden)]
    pub fn new(inner: &'a mut dyn GoalCxBackend) -> Self {
        Self { inner }
    }
    /// The mob this goal runs on, a fresh handle each call: valid until the
    /// world reopens, as every handle is.
    pub fn mob(&self) -> MobRef {
        self.inner.mob()
    }
    /// The read view of the mob's tick: the ticking mob directly, other
    /// entities from the tick's snapshot, `None` where a read is not carried.
    pub fn host(&self) -> &dyn Host {
        self.inner.host()
    }
    /// The mob's own random (`mob.getRandom()`): the stream vanilla's goals
    /// draw from, so a mod's draws keep the mob's stream in shape.
    pub fn random(&mut self) -> &mut LegacyRandom {
        self.inner.random()
    }
    /// `getNavigation().moveTo(x, y, z, speed)`: start a path to `at`. False
    /// when the numbers are not ones the pathfinder takes or no path starts.
    /// As in vanilla, a goal of the mob's own that creates a path replaces
    /// this one next tick.
    pub fn move_to(&mut self, at: [f64; 3], speed: f64) -> bool {
        self.inner.move_to(at, speed)
    }
    /// `getNavigation().moveTo(path, speed)`: follow a path the mod computed,
    /// as [`MobRef::move_to_path`](crate::MobRef::move_to_path) does on the
    /// handle. The engine classifies each node's type on submit and trims the
    /// path; the path is followed as given rather than judged by that type.
    /// A supplied path keeps no recompute target, so a block change on it or
    /// the stuck check drops it without a search. As in vanilla, a goal of the
    /// mob's own that creates a path replaces this one next tick. The mob this
    /// goal runs on is always there, so the refusals are `NotFinite` and
    /// `Empty`, the same [`MoveToPathError`] the handle answers.
    pub fn move_to_path(&mut self, path: Vec<PathNode>, speed: f64) -> Result<(), MoveToPathError> {
        self.inner.move_to_path(path, speed)
    }
    /// `getNavigation().stop()`.
    pub fn stop_navigation(&mut self) {
        self.inner.stop_navigation()
    }
    /// `getLookControl().setLookAt(x, y, z)`.
    pub fn look_at(&mut self, at: [f64; 3]) {
        self.inner.look_at(at)
    }
    /// `setTarget`; `None` clears it. The target resolves through the tick's
    /// view: a mob, or the player the tick sees. False when the target cannot
    /// be stored — the mob's brain owns its target, as the write handle's own
    /// rules refuse — and then the mob's target is unchanged.
    pub fn set_target(&mut self, target: Option<LivingRef>) -> bool {
        self.inner.set_target(target)
    }
    /// `getJumpControl().jump()`.
    pub fn jump(&mut self) {
        self.inner.jump()
    }
    /// `Entity.getDeltaMovement`: the mob's current velocity in blocks per
    /// tick, including any write this goal made earlier in the same call.
    pub fn delta_movement(&self) -> [f64; 3] {
        self.inner.delta_movement()
    }
    /// `Entity.setDeltaMovement`: replace the mob's velocity in blocks per
    /// tick. Returns `false` and leaves the velocity unchanged when any
    /// component is non-finite (`NaN` or infinite). Does not force an
    /// immediate client sync (`needs_sync` is unchanged), matching vanilla's
    /// `setDeltaMovement`.
    pub fn set_delta_movement(&mut self, velocity: [f64; 3]) -> bool {
        self.inner.set_delta_movement(velocity)
    }
    /// `Entity.addDeltaMovement`: add `delta` to the mob's velocity in blocks
    /// per tick. Returns `false` and leaves the velocity unchanged when any
    /// component of `delta` is non-finite or the resulting sum is non-finite.
    pub fn add_delta_movement(&mut self, delta: [f64; 3]) -> bool {
        self.inner.add_delta_movement(delta)
    }
}

// hidden: a game-side helper, not part of the mod surface
#[doc(hidden)]
pub trait GoalCxBackend {
    /// `GoalContext::host`.
    fn host(&self) -> &dyn Host;
    /// `GoalContext::mob`.
    fn mob(&self) -> MobRef;
    /// `GoalContext::random`.
    fn random(&mut self) -> &mut LegacyRandom;
    /// `GoalContext::move_to`.
    fn move_to(&mut self, at: [f64; 3], speed: f64) -> bool;
    /// `GoalContext::move_to_path`.
    fn move_to_path(&mut self, path: Vec<PathNode>, speed: f64) -> Result<(), MoveToPathError>;
    /// `GoalContext::stop_navigation`.
    fn stop_navigation(&mut self);
    /// `GoalContext::look_at`.
    fn look_at(&mut self, at: [f64; 3]);
    /// `GoalContext::set_target`.
    fn set_target(&mut self, target: Option<LivingRef>) -> bool;
    /// `GoalContext::jump`.
    fn jump(&mut self);
    /// `GoalContext::delta_movement`.
    fn delta_movement(&self) -> [f64; 3];
    /// `GoalContext::set_delta_movement`.
    fn set_delta_movement(&mut self, velocity: [f64; 3]) -> bool;
    /// `GoalContext::add_delta_movement`.
    fn add_delta_movement(&mut self, delta: [f64; 3]) -> bool;
}


/// The lifecycle operation a wasm mob goal is being asked for.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, horizon_mod_api_macros::Wire)]
pub enum WasmGoalOp {
    /// `Goal.canUse`: may the goal start now?
    CanUse,
    /// `Goal.canContinueToUse`: does a running goal keep running?
    CanContinue,
    /// `Goal.start`: the goal began running.
    Start,
    /// `Goal.stop`: the goal stopped, was replaced or finished.
    Stop,
    /// `Goal.tick`: the goal's running tick.
    Tick,
}

/// One write a wasm goal asks the engine to apply after its callback returns,
/// through the same [`GoalContext`] methods a native goal uses.
#[non_exhaustive]
#[derive(Clone, Debug, horizon_mod_api_macros::Wire)]
pub enum WasmGoalWrite {
    /// `getNavigation().moveTo(x, y, z, speed)`.
    MoveTo([f64; 3], f64),
    /// `getNavigation().moveTo(path, speed)`.
    MoveToPath(Vec<PathNode>, f64),
    /// `getNavigation().stop()`.
    StopNavigation,
    /// `getLookControl().setLookAt(x, y, z)`.
    LookAt([f64; 3]),
    /// `setTarget`; `None` clears it.
    SetTarget(Option<LivingRef>),
    /// `getJumpControl().jump()`.
    Jump,
    /// `Entity.setDeltaMovement`.
    SetDeltaMovement([f64; 3]),
    /// `Entity.addDeltaMovement`.
    AddDeltaMovement([f64; 3]),
}

/// What a wasm mob goal answers for one lifecycle call. `value` is the
/// `can_use`/`can_continue` answer (ignored for start/stop/tick); `writes`
/// are applied in order through the tick's `GoalContext` after the callback.
#[derive(Clone, Debug, Default, horizon_mod_api_macros::Wire)]
pub struct WasmGoalAnswer {
    /// The boolean answer of `can_use` / `can_continue`.
    pub value: bool,
    /// Writes for the engine's own goal context, in order.
    pub writes: Vec<WasmGoalWrite>,
}

impl WasmGoalAnswer {
    /// An answer with `value` and no writes.
    pub fn new(value: bool) -> Self {
        Self { value, writes: Vec::new() }
    }
    /// Add a write.
    pub fn write(mut self, write: WasmGoalWrite) -> Self {
        self.writes.push(write);
        self
    }
}

/// A wasm mod's own mob goal. It is created fresh for every mob construction
/// (via `Default`), just as a native goal is built in `register_goals`; state
/// lives in the guest and is never saved. Register it in `Hooks::register`
/// with `r.wasm_goal::<MyGoal>("minecraft:zombie", priority, target)`, and
/// forward `Hooks::wasm_mob_goal` to [`dispatch_registered_wasm_goal`].
///
/// This is the wasm subset: reads go through `cx.host()` and `cx.mob()`;
/// writes are queued in `cx` and applied after the callback through the same
/// `GoalContext` methods native goals use. `flags`, `requires_update_every_tick`,
/// `is_interruptable` and `name` are read once from a `Default` instance at
/// registration.
pub trait WasmGoal: Send + Sync + 'static {
    /// The flags the goal claims while it runs.
    fn flags(&self) -> GoalFlags { GoalFlags::NONE }
    /// The goal's name for debugging.
    fn name(&self) -> &'static str {
        std::any::type_name::<Self>().rsplit("::").next().unwrap_or("WasmGoal")
    }
    /// Tick every tick, rather than vanilla's reduced cadence.
    fn requires_update_every_tick(&self) -> bool { false }
    /// Whether a higher-priority goal may interrupt this one.
    fn is_interruptable(&self) -> bool { true }
    /// `Goal.canUse`.
    fn can_use(&mut self, cx: &mut WasmGoalCx<'_>) -> bool;
    /// `Goal.canContinueToUse`; defaults to `can_use`.
    fn can_continue(&mut self, cx: &mut WasmGoalCx<'_>) -> bool { self.can_use(cx) }
    /// `Goal.start`.
    fn start(&mut self, _cx: &mut WasmGoalCx<'_>) {}
    /// `Goal.stop`.
    fn stop(&mut self, _cx: &mut WasmGoalCx<'_>) {}
    /// `Goal.tick`.
    fn tick(&mut self, _cx: &mut WasmGoalCx<'_>) {}
}

/// What a wasm goal callback runs with: the tick's read view, its own mob
/// handle, and a queue of writes applied after the callback returns.
pub struct WasmGoalCx<'a> {
    host: &'a dyn Host,
    mob: MobRef,
    writes: &'a mut Vec<WasmGoalWrite>,
    movement: Option<[f64; 3]>,
}
impl<'a> WasmGoalCx<'a> {
    fn new(host: &'a dyn Host, mob: MobRef, writes: &'a mut Vec<WasmGoalWrite>) -> Self {
        Self { host, mob, writes, movement: None }
    }
    /// The tick's read view (the ticking mob and the snapshot; see `GoalContext::host`).
    pub fn host(&self) -> &dyn Host { self.host }
    /// The mob this goal runs on.
    pub fn mob(&self) -> MobRef { self.mob }
    /// `getNavigation().moveTo(x, y, z, speed)`: queued for after the callback.
    /// False only for non-finite coordinates/speed outside the navigation input boundary.
    pub fn move_to(&mut self, at: [f64; 3], speed: f64) -> bool {
        if !speed.is_finite() || at.iter().any(|v| !v.is_finite() || v.abs() > 2_000_000_000.0) {
            return false;
        }
        self.writes.push(WasmGoalWrite::MoveTo(at, speed));
        true
    }
    /// `getNavigation().moveTo(path, speed)`: queued for after the callback.
    /// Non-finite nodes/speed or an empty path are refused before queueing.
    pub fn move_to_path(&mut self, path: Vec<PathNode>, speed: f64) -> Result<(), MoveToPathError> {
        if !speed.is_finite() || path.iter().any(|n| !n.x.is_finite() || !n.y.is_finite() || !n.z.is_finite()) {
            return Err(MoveToPathError::NotFinite);
        }
        if path.is_empty() {
            return Err(MoveToPathError::Empty);
        }
        self.writes.push(WasmGoalWrite::MoveToPath(path, speed));
        Ok(())
    }
    /// `getNavigation().stop()`.
    pub fn stop_navigation(&mut self) { self.writes.push(WasmGoalWrite::StopNavigation); }
    /// `getLookControl().setLookAt(x, y, z)`; non-finite coordinates are ignored.
    pub fn look_at(&mut self, at: [f64; 3]) {
        if at.iter().all(|v| v.is_finite()) {
            self.writes.push(WasmGoalWrite::LookAt(at));
        }
    }
    /// `setTarget`; `None` clears it. Queued for the engine's validation/applying path.
    pub fn set_target(&mut self, target: Option<LivingRef>) -> bool {
        self.writes.push(WasmGoalWrite::SetTarget(target));
        true
    }
    /// `getJumpControl().jump()`.
    pub fn jump(&mut self) { self.writes.push(WasmGoalWrite::Jump); }
    /// The mob's current velocity, reflecting writes queued earlier in this callback.
    pub fn delta_movement(&self) -> [f64; 3] {
        self.movement.unwrap_or([0.0; 3])
    }
    /// `Entity.setDeltaMovement`; non-finite velocities are refused.
    pub fn set_delta_movement(&mut self, velocity: [f64; 3]) -> bool {
        if velocity.iter().any(|v| !v.is_finite()) { return false; }
        self.writes.push(WasmGoalWrite::SetDeltaMovement(velocity));
        self.movement = Some(velocity);
        true
    }
    /// `Entity.addDeltaMovement`; non-finite inputs/results are refused.
    pub fn add_delta_movement(&mut self, delta: [f64; 3]) -> bool {
        if delta.iter().any(|v| !v.is_finite()) { return false; }
        let now = self.delta_movement();
        let sum = [now[0] + delta[0], now[1] + delta[1], now[2] + delta[2]];
        if sum.iter().any(|v| !v.is_finite()) { return false; }
        self.writes.push(WasmGoalWrite::AddDeltaMovement(delta));
        self.movement = Some(sum);
        true
    }
}

/// The host-side declaration of one wasm mob goal (saved in `Installed`).
#[derive(Clone, Copy, Debug)]
pub struct WasmGoalDecl {
    /// Guest-local goal kind id.
    pub kind: u32,
    /// `GoalSelector.addGoal` priority.
    pub priority: i32,
    /// True for the target selector, false for the goal selector.
    pub target: bool,
    /// Claimed goal flags.
    pub flags: GoalFlags,
    /// Tick every tick.
    pub every_tick: bool,
    /// Whether higher-priority goals may interrupt it.
    pub interruptable: bool,
    /// Debug name.
    pub name: &'static str,
    /// Owning mod id (`[mod] id`).
    pub mod_id: &'static str,
    /// Owning mod dispatch index (for enabling/disabling).
    pub mod_index: usize,
}

type WasmGoalFactory = Box<dyn Fn() -> Box<dyn WasmGoal>>;

thread_local! {
    static WASM_GOAL_FACTORIES: std::cell::RefCell<Vec<WasmGoalFactory>> = const { std::cell::RefCell::new(Vec::new()) };
    static WASM_GOAL_STATES: std::cell::RefCell<std::collections::HashMap<(u32, u32), Box<dyn WasmGoal>>> = std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Register a guest goal factory kind for `P` (wasm guest only).
#[doc(hidden)]
pub fn wasm_goal_register_factory<P: WasmGoal + Default>() -> u32 {
    WASM_GOAL_FACTORIES.with(|factories| {
        let mut factories = factories.borrow_mut();
        let kind = u32::try_from(factories.len()).expect("more wasm goal kinds than u32");
        factories.push(Box::new(|| Box::new(P::default()) as Box<dyn WasmGoal>));
        kind
    })
}

/// Forget every registered wasm goal factory/state (test helper).
#[doc(hidden)]
pub fn wasm_goal_clear_registry() {
    WASM_GOAL_FACTORIES.with(|f| f.borrow_mut().clear());
    WASM_GOAL_STATES.with(|s| s.borrow_mut().clear());
}

/// Route a `Hooks::wasm_mob_goal` event to the goal factory/state the mod
/// registered with `Registrar::wasm_goal`. Call it from the mod's one forwarding
/// `wasm_mob_goal` hook; `host`, `kind`, `instance`, `op` and `mob` are the
/// event's fields. Unknown kinds/instances answer None.
pub fn dispatch_registered_wasm_goal(
    host: &dyn Host,
    kind: u32,
    instance: u32,
    op: WasmGoalOp,
    mob: MobRef,
) -> Option<WasmGoalAnswer> {
    let key = (kind, instance);
    let mut state = WASM_GOAL_STATES.with(|states| states.borrow_mut().remove(&key));
    if state.is_none() {
        state = WASM_GOAL_FACTORIES.with(|factories| {
            factories.borrow().get(kind as usize).map(|factory| factory())
        });
    }
    let mut goal = state?;
    let mut writes = Vec::new();
    let value = {
        let mut cx = WasmGoalCx::new(host, mob, &mut writes);
        match op {
            WasmGoalOp::CanUse => goal.can_use(&mut cx),
            WasmGoalOp::CanContinue => goal.can_continue(&mut cx),
            WasmGoalOp::Start => { goal.start(&mut cx); true }
            WasmGoalOp::Stop => { goal.stop(&mut cx); true }
            WasmGoalOp::Tick => { goal.tick(&mut cx); true }
        }
    };
    WASM_GOAL_STATES.with(|states| { states.borrow_mut().insert(key, goal); });
    Some(WasmGoalAnswer { value, writes })
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EntityRef, Host, MobRef, WorldEpoch};

    /// The registrar over a recording backend, as the game builds it.
    struct Recording {
        goals: Vec<(i32, &'static str)>,
        targets: Vec<(i32, &'static str)>,
    }
    impl GoalRegistrarBackend for Recording {
        fn add_goal(&mut self, priority: i32, goal: Box<dyn Goal>) {
            self.goals.push((priority, goal.name()));
        }
        fn add_target_goal(&mut self, priority: i32, goal: Box<dyn Goal>) {
            self.targets.push((priority, goal.name()));
        }
        fn mob_id(&self) -> &str {
            "minecraft:zombie"
        }
    }

    #[derive(Default)]
    struct Probe;
    impl Goal for Probe {
        fn flags(&self) -> GoalFlags {
            GoalFlags::MOVE
        }
        fn can_use(&mut self, _: &mut GoalContext<'_>) -> bool {
            true
        }
        fn name(&self) -> &'static str {
            "Probe"
        }
    }

    #[test]
    fn the_registrar_feeds_both_selectors_and_reads_the_type() {
        let mut backend = Recording {
            goals: Vec::new(),
            targets: Vec::new(),
        };
        let mut goals = GoalRegistrar::new(&mut backend);
        goals.add_goal(3, Probe);
        goals.add_target_goal(2, Probe);
        assert_eq!(goals.mob().id(), "minecraft:zombie");
        assert_eq!(backend.goals, [(3, "Probe")]);
        assert_eq!(backend.targets, [(2, "Probe")]);
    }

    #[test]
    fn flag_sets_union_and_contain() {
        assert!(GoalFlags::MOVE.contains(GoalFlags::MOVE));
        assert!(!GoalFlags::MOVE.contains(GoalFlags::LOOK));
        let both = GoalFlags::MOVE.union(GoalFlags::LOOK);
        assert!(both.contains(GoalFlags::MOVE));
        assert!(both.contains(GoalFlags::LOOK));
        assert!(!both.contains(GoalFlags::JUMP));
    }

    struct EmptyHost;
    impl Host for EmptyHost {}
    mod_api::impl_host_areas!(EmptyHost);

    #[derive(Default)]
    struct CountGoal {
        ticks: u32,
    }
    impl WasmGoal for CountGoal {
        fn flags(&self) -> GoalFlags {
            GoalFlags::LOOK
        }
        fn name(&self) -> &'static str {
            "CountGoal"
        }
        fn can_use(&mut self, cx: &mut WasmGoalCx<'_>) -> bool {
            let _ = cx.set_delta_movement([1.0, 0.0, 0.0]);
            let _ = cx.add_delta_movement([0.0, 1.0, 0.0]);
            assert_eq!(cx.delta_movement(), [1.0, 1.0, 0.0]);
            let moved = cx.move_to([1.0, 64.0, 2.0], 0.5);
            cx.look_at([1.0, 64.0, 2.0]);
            moved
        }
        fn tick(&mut self, cx: &mut WasmGoalCx<'_>) {
            self.ticks += 1;
            let _ = cx.set_delta_movement([0.0, f64::from(self.ticks), 0.0]);
        }
    }

    #[test]
    fn wasm_goal_dispatch_keeps_state_per_instance_and_queues_writes() {
        wasm_goal_clear_registry();
        let kind = wasm_goal_register_factory::<CountGoal>();
        assert_eq!(kind, 0);
        let mob1 = MobRef::new(crate::EntityRef::new(crate::WorldEpoch::new(1), 1));
        let mob2 = MobRef::new(crate::EntityRef::new(crate::WorldEpoch::new(1), 2));
        let host = EmptyHost;

        let can = dispatch_registered_wasm_goal(&host, kind, 1, WasmGoalOp::CanUse, mob1).unwrap();
        assert!(can.value);
        assert!(matches!(can.writes[0], WasmGoalWrite::SetDeltaMovement([1.0, 0.0, 0.0])));
        assert!(matches!(can.writes[1], WasmGoalWrite::AddDeltaMovement([0.0, 1.0, 0.0])));
        assert!(matches!(can.writes[2], WasmGoalWrite::MoveTo([1.0, 64.0, 2.0], 0.5)));
        assert!(matches!(can.writes[3], WasmGoalWrite::LookAt([1.0, 64.0, 2.0])));

        let tick1 = dispatch_registered_wasm_goal(&host, kind, 1, WasmGoalOp::Tick, mob1).unwrap();
        assert!(tick1.value);
        assert!(matches!(tick1.writes[0], WasmGoalWrite::SetDeltaMovement([0.0, 1.0, 0.0])));
        let tick2 = dispatch_registered_wasm_goal(&host, kind, 1, WasmGoalOp::Tick, mob1).unwrap();
        assert!(matches!(tick2.writes[0], WasmGoalWrite::SetDeltaMovement([0.0, 2.0, 0.0])));
        // A second instance starts with its own fresh state.
        let tick_other = dispatch_registered_wasm_goal(&host, kind, 2, WasmGoalOp::Tick, mob2).unwrap();
        assert!(matches!(tick_other.writes[0], WasmGoalWrite::SetDeltaMovement([0.0, 1.0, 0.0])));
        // Unknown kind/instance answers None.
        assert!(dispatch_registered_wasm_goal(&host, 999, 1, WasmGoalOp::CanUse, mob1).is_none());
        wasm_goal_clear_registry();
    }

    #[derive(Default)]
    struct LifecycleGoal {
        ticks: u32,
        active: bool,
    }
    impl WasmGoal for LifecycleGoal {
        fn flags(&self) -> GoalFlags {
            GoalFlags::MOVE
        }
        fn name(&self) -> &'static str {
            "LifecycleGoal"
        }
        fn can_use(&mut self, cx: &mut WasmGoalCx<'_>) -> bool {
            cx.look_at([4.0, 65.0, 6.0]);
            true
        }
        fn start(&mut self, cx: &mut WasmGoalCx<'_>) {
            assert!(!self.active);
            self.active = true;
            cx.stop_navigation();
        }
        fn tick(&mut self, cx: &mut WasmGoalCx<'_>) {
            assert!(self.active, "start state must survive into tick");
            self.ticks += 1;
            assert!(cx.move_to([f64::from(self.ticks), 64.0, 0.0], 0.25));
        }
        fn can_continue(&mut self, cx: &mut WasmGoalCx<'_>) -> bool {
            assert!(self.active, "start state must survive into can_continue");
            cx.jump();
            self.ticks < 2
        }
        fn stop(&mut self, cx: &mut WasmGoalCx<'_>) {
            assert!(self.active);
            self.active = false;
            assert!(cx.move_to([f64::from(self.ticks), 64.0, 1.0], 0.25));
            cx.set_target(None);
        }
    }

    #[test]
    fn wasm_goal_dispatch_runs_lifecycle_and_keeps_state_between_callbacks() {
        wasm_goal_clear_registry();
        let kind = wasm_goal_register_factory::<LifecycleGoal>();
        let mob = MobRef::new(crate::EntityRef::new(crate::WorldEpoch::new(1), 1));
        let host = EmptyHost;

        let can = dispatch_registered_wasm_goal(&host, kind, 7, WasmGoalOp::CanUse, mob).unwrap();
        assert!(can.value);
        assert_eq!(can.writes.len(), 1);
        assert!(matches!(can.writes[0], WasmGoalWrite::LookAt([4.0, 65.0, 6.0])));

        let start = dispatch_registered_wasm_goal(&host, kind, 7, WasmGoalOp::Start, mob).unwrap();
        assert!(start.value);
        assert_eq!(start.writes.len(), 1);
        assert!(matches!(start.writes[0], WasmGoalWrite::StopNavigation));

        let tick1 = dispatch_registered_wasm_goal(&host, kind, 7, WasmGoalOp::Tick, mob).unwrap();
        assert!(tick1.value);
        assert_eq!(tick1.writes.len(), 1);
        assert!(matches!(tick1.writes[0], WasmGoalWrite::MoveTo([1.0, 64.0, 0.0], 0.25)));

        let cont1 = dispatch_registered_wasm_goal(&host, kind, 7, WasmGoalOp::CanContinue, mob).unwrap();
        assert!(cont1.value);
        assert_eq!(cont1.writes.len(), 1);
        assert!(matches!(cont1.writes[0], WasmGoalWrite::Jump));

        let tick2 = dispatch_registered_wasm_goal(&host, kind, 7, WasmGoalOp::Tick, mob).unwrap();
        assert_eq!(tick2.writes.len(), 1);
        assert!(matches!(tick2.writes[0], WasmGoalWrite::MoveTo([2.0, 64.0, 0.0], 0.25)));

        let cont2 = dispatch_registered_wasm_goal(&host, kind, 7, WasmGoalOp::CanContinue, mob).unwrap();
        assert!(!cont2.value);
        assert!(matches!(cont2.writes[0], WasmGoalWrite::Jump));

        let stop = dispatch_registered_wasm_goal(&host, kind, 7, WasmGoalOp::Stop, mob).unwrap();
        assert!(stop.value);
        assert_eq!(stop.writes.len(), 2);
        assert!(matches!(stop.writes[0], WasmGoalWrite::MoveTo([2.0, 64.0, 1.0], 0.25)));
        assert!(matches!(stop.writes[1], WasmGoalWrite::SetTarget(None)));
        wasm_goal_clear_registry();
    }

    #[test]
    fn wasm_goal_cx_refuses_invalid_write_inputs_before_queueing() {
        let mut writes = Vec::new();
        let mob = MobRef::new(crate::EntityRef::new(crate::WorldEpoch::new(1), 1));
        let host = EmptyHost;
        let mut cx = WasmGoalCx::new(&host, mob, &mut writes);
        assert!(!cx.move_to([f64::NAN, 0.0, 0.0], 1.0));
        assert!(!cx.move_to([0.0, 0.0, 0.0], f64::INFINITY));
        assert!(cx.move_to_path(Vec::new(), 1.0).is_err());
        assert!(!cx.set_delta_movement([f64::NAN, 0.0, 0.0]));
        assert!(cx.add_delta_movement([f64::INFINITY, 0.0, 0.0]) == false);
        cx.look_at([f64::NAN, 0.0, 0.0]);
        assert!(writes.is_empty());
    }
}
