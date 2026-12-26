use super::*;

impl Game<'_> {
    /// The RGB colour of the sky this frame, `partial` ticks past the last tick: the dimension
    /// and biome sky colour as it comes in. A client mod may tint it; only finite components in
    /// 0..=1 are accepted and any other write keeps the game's whole colour.
    pub(in crate::game) fn native_compute_sky_color(
        &self,
        partial: f32,
        camera: [f64; 3],
        rgb: &mut [f32; 3],
    ) {
        self.fire_compute_sky_color(partial, camera, rgb);
    }
}

#[cfg(test)]
mod tests {
    use mod_api::{ClientHost, ComputeSkyColorEvent, Hooks, ModEntry};
    use mod_platform::testing::with_mods;

    /// Tints the sky dark purple.
    struct Tint;
    #[mod_api::__subscriptions]
    impl Hooks for Tint {
        fn compute_sky_color(&self, _: &dyn ClientHost, event: &mut ComputeSkyColorEvent<'_>) {
            *event.rgb = [0.3, 0.1, 0.35];
        }
    }

    /// A client mod's write reaches the frame's sky colour, and the hook is asked in a client
    /// of a world.
    #[test]
    #[ignore = "daily"]
    fn a_client_mod_tints_the_sky() {
        let mods: mod_api::Mods = vec![ModEntry::new("tint", Box::new(Tint))].into();
        with_mods(mods, || {
            crate::game::native_entity_refs::tests::with_client_game(|game| {
                let mut rgb = [0.5, 0.6, 0.9];
                game.native_compute_sky_color(0.0, [0.0; 3], &mut rgb);
                assert_eq!(rgb, [0.3, 0.1, 0.35]);
            });
        });
    }
}
