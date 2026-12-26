use super::*;

impl Game<'_> {
    /// The crafting grid's result, as the mods' `crafting_result` answers it.
    pub(in crate::game) fn native_crafting_result(&self, call: mod_api::__private::CraftingResultCall<'_>) {
        self.fire_crafting_result(call);
    }
}
