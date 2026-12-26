use super::*;

/// The hook point. Engine callers drive wasm goals through the goal adapter and
/// the generated dispatcher directly; this wrapper keeps the hook catalog's
/// native entry point in the usual place.
impl Game<'_> {
    pub(in crate::game) fn native_wasm_mob_goal(
        &self,
        call: mod_api::__private::WasmMobGoalCall<'_>,
    ) {
        self.fire_wasm_mob_goal(call);
    }
}
