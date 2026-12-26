//! NCLR: `mob_break_block` and `mob_stop_breaking_block` host calls.
use super::{Game, commands::Target};
use mod_api::MobRef;

impl Game<'_> {
    /// Start or continue `mob` breaking the block at `pos` (`mob_break_block`).
    pub(super) fn mob_break_block(&mut self, mob: MobRef, pos: [i32; 3], drop: bool) -> bool {
        let Some(Target::Mob(id)) = self.native_entity_target(mob.entity()) else {
            return false;
        };
        self.mob_break_block_by_id(id, pos, drop)
    }

    /// Stop `mob`'s block-breaking job and remove its crack (`mob_stop_breaking_block`).
    pub(super) fn mob_stop_breaking_block(&mut self, mob: MobRef) -> bool {
        let Some(Target::Mob(id)) = self.native_entity_target(mob.entity()) else {
            return false;
        };
        self.mob_stop_breaking_by_id(id)
    }
}
#[cfg(test)]
mod tests {
    use super::super::native_entity_refs::tests::{bind_local_player, with_game};
    use horizon_client::mobs::Mob;
    use horizon_client::{chunk::Chunk, motion::PlayerMotion};
    use horizon_core::geometry::Vec3;
    use mod_api::MobRef;
    use std::sync::Arc;

    fn level(game: &mut super::Game<'_>) {
        game.options.dedicated = Some(Vec::new());
        for (x, z) in (-1..=1).flat_map(|x| (-1..=1).map(move |z| (x, z))) {
            let mut chunk = Chunk::empty(x, z);
            chunk.lit = true;
            game.world.chunks.insert((x, z), Arc::new(chunk));
        }
        let stone = game
            .pack
            .assets
            .registry
            .default_state("minecraft:stone")
            .unwrap();
        for x in 0..16 {
            for z in 0..16 {
                game.world.set(x, 64, z, stone).unwrap();
            }
        }
        game.player = Some(PlayerMotion::new(game.motion, Vec3::ZERO).unwrap());
        bind_local_player(game, 20, 123);
    }

    fn add(game: &mut super::Game<'_>, id: u32, name: &str, at: Vec3) -> MobRef {
        let kind = game.res.mob_types().get(name).unwrap().clone();
        let mut m = Mob::new(id, kind, at, 0.0);
        m.on_ground = true;
        game.mobs.push(m);
        game.mob(game.entity(id).unwrap()).unwrap()
    }

    #[test]
    #[ignore = "daily"]
    fn breaks_with_progress_and_only_removes_when_done() {
        with_game(|game| {
            level(game);
            let dirt = game
                .pack
                .assets
                .registry
                .default_state("minecraft:dirt")
                .unwrap();
            game.world.set(4, 65, 3, dirt).unwrap();
            let zombie = add(game, 40, "minecraft:zombie", Vec3::new(3.5, 65.0, 3.5));
            assert!(game.mob_break_block(zombie, [4, 65, 3], true));
            assert_eq!(game.world.block(4, 65, 3), dirt);
            game.world.game_time += 1;
            game.tick_mobs().unwrap();
            assert_eq!(game.world.block(4, 65, 3), dirt);
            let job = game.mob_break_jobs.get(&40).unwrap();
            assert!(job.progress > 0.0 && job.progress < 1.0);
            assert!((0..=9).contains(&job.stage));
            assert_eq!(job.stage, (job.progress * 10.0) as i32);
            let mut ticks = 1;
            while game.world.block(4, 65, 3) == dirt && ticks < 120 {
                game.world.game_time += 1;
                game.tick_mobs().unwrap();
                ticks += 1;
            }
            assert_ne!(game.world.block(4, 65, 3), dirt);
            assert!(game.mob_break_jobs.get(&40).is_none());

            game.world.set(4, 65, 3, dirt).unwrap();
            assert!(game.mob_break_block(zombie, [4, 65, 3], false));
            assert!(game.mob_stop_breaking_block(zombie));
            for _ in 0..30 {
                game.world.game_time += 1;
                game.tick_mobs().unwrap();
            }
            assert_eq!(game.world.block(4, 65, 3), dirt);
        });
    }
}
