//! Wasm custom mob goal registration: a guest names a goal kind and its
//! metadata; the goal callbacks cross through `Hooks::wasm_mob_goal`.
use super::*;

/// Registrar operations for wasm mod custom mob goals.
pub trait WasmGoalsRegistrar {
    /// Attach a wasm goal kind to every mob of entity type `entity`; the guest
    /// answers its lifecycle through `Hooks::wasm_mob_goal`. Only a wasm mod
    /// may call this; native mods use `EntityPart::register_goals` instead.
    fn attach_wasm_goal(
        &mut self,
        entity: &str,
        kind: u32,
        priority: i32,
        target: bool,
        flags: crate::GoalFlags,
        every_tick: bool,
        interruptable: bool,
        name: &str,
    );
}

impl dyn crate::Registrar + '_ {
    /// Register wasm goal `P` for `entity` (e.g. `"minecraft:zombie"`) at
    /// `priority`; `target` puts it on the target selector. The goal is built
    /// with `Default` for each mob construction. Forward your `Hooks::wasm_mob_goal`
    /// method to [`crate::dispatch_registered_wasm_goal`].
    pub fn wasm_goal<P: crate::WasmGoal + Default>(
        &mut self,
        entity: &str,
        priority: i32,
        target: bool,
    ) {
        let goal = P::default();
        let kind = crate::wasm_goal_register_factory::<P>();
        self.attach_wasm_goal(
            entity,
            kind,
            priority,
            target,
            goal.flags(),
            goal.requires_update_every_tick(),
            goal.is_interruptable(),
            goal.name(),
        );
    }
}
