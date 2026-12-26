use super::*;

impl Game<'_> {
    /// Collect removals independently of the original additions event.
    pub(in crate::game) fn native_remove_creative_mode_tab_contents(
        &mut self,
        tab: &str,
        has_permissions: bool,
        remove: &mut Vec<ItemStack>,
    ) {
        self.fire_remove_creative_mode_tab_contents(tab, has_permissions, remove);
    }
}
