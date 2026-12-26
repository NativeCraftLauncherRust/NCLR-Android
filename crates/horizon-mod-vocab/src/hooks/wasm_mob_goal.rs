//! The `wasm_mob_goal` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// A wasm mod goal registered with `Registrar::wasm_goal` is asked one
    /// lifecycle operation. Only the mod `provider` that registered the goal
    /// is called. `kind` is the guest goal kind id, `instance` identifies one
    /// goal object on one mob, and `mob` is the ticking mob in its goal view.
    /// `op` is CanUse, CanContinue, Start, Stop or Tick. Answer with `Some`
    /// containing `value` (the can-use/can-continue answer) and writes to apply
    /// after the callback through the engine's goal context; `host` is the
    /// read-only goal view. Wasm custom goals are server-side only.
    #[hook(
        side = "server",
        contract = "replace",
        out = "answer",
        answered_by = "mod",
        owner = "provider",
        host = "read",
        neoforge = "none (Horizon wasm custom mob goals)"
    )]
    fn wasm_mob_goal(
        provider: &str,
        kind: u32,
        instance: u32,
        op: mod_api::WasmGoalOp,
        mob: mod_api::MobRef,
        answer: &mut Option<mod_api::Answered<mod_api::WasmGoalAnswer>>,
    );
}
