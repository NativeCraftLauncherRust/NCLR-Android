use super::*;

impl Game<'_> {
    /// `mob_projectile_launch`: a mob's projectile before it enters the level.
    #[inline(always)]
    pub(in crate::game) fn native_mob_projectile_launch(
        &mut self,
        call: mod_api::__private::MobProjectileLaunchCall<'_>,
    ) {
        self.fire_mob_projectile_launch(call);
    }
}
