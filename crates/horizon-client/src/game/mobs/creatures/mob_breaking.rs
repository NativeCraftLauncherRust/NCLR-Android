//! NCLR: mobs breaking blocks with mining progress (`mob_break_block`).
//!
//! A job belongs to one mob and one block. Each server creature tick adds the
//! block's `BlockBehaviour.getDestroyProgress` from hardness, the mob's
//! main-hand tool speed and whether it is on the ground, sends the changing
//! crack stage to players within 32 blocks, and breaks the block through the
//! game's own `MobEvent::BreakBlock` once the progress reaches 1.

use super::*;
use horizon_client::mobs::{MobBreakJob, MobEvent};
use horizon_items::mining::{DestroySpeedModifiers, destroy_progress, destroy_speed};

/// How far the block's centre may be from the mob's feet while it breaks it.
const MOB_BREAK_REACH: f64 = 6.0;

fn within_reach(mob: &Mob, pos: [i32; 3]) -> bool {
    let dx = mob.position.x - (f64::from(pos[0]) + 0.5);
    let dy = mob.position.y - (f64::from(pos[1]) + 0.5);
    let dz = mob.position.z - (f64::from(pos[2]) + 0.5);
    dx * dx + dy * dy + dz * dz <= MOB_BREAK_REACH * MOB_BREAK_REACH
}

impl Game<'_> {
    /// The block state `mob_id` may start breaking at `pos` now, or None when
    /// the mob is stale, dead, removed or out of reach, the block is air or
    /// unbreakable, or griefing / `canEntityDestroy` refuses.
    fn mob_break_target(&self, mob_id: u32, pos: [i32; 3]) -> Option<horizon_world::registry::BlockStateId> {
        let mob = self
            .mobs
            .iter()
            .find(|m| m.id == mob_id && !m.removed && m.alive())?;
        if !within_reach(mob, pos) {
            return None;
        }
        let state = self.world.block(pos[0], pos[1], pos[2]);
        let (is_air, hardness) = {
            let facts = self.res.facts();
            let facts = facts.get(state);
            (self.res.facts().is_air(state), facts.hardness)
        };
        if is_air || !hardness.is_finite() || hardness < 0.0 {
            return None;
        }
        if !self.can_entity_grief(Some(mob_id)) {
            return None;
        }
        if !self.entity_may_destroy(mob_id, pos, true) {
            return None;
        }
        Some(state)
    }

    /// `ServerLevel.destroyBlockProgress` for a mob's job: `-1` removes its
    /// crack; stages 0..=9 show it.
    fn clear_mob_break_crack(&mut self, mob_id: u32, job: &MobBreakJob) {
        if job.stage >= 0 {
            self.server_destroy_block_progress(mob_id as i32, job.pos, -1);
        }
    }

    /// NCLR host call `mob_break_block`'s game side (mob id already resolved).
    pub(in crate::game) fn mob_break_block_by_id(
        &mut self,
        mob_id: u32,
        pos: [i32; 3],
        drop: bool,
    ) -> bool {
        if !self.is_logical_server() {
            return false;
        }
        if let Some(job) = self.mob_break_jobs.get(&mob_id) {
            if job.pos == pos {
                let still_valid = self.mob_break_target(mob_id, pos) == Some(job.state);
                if still_valid {
                    if let Some(job) = self.mob_break_jobs.get_mut(&mob_id) {
                        job.drop = drop;
                    }
                    return true;
                }
                self.mob_stop_breaking_by_id(mob_id);
                return false;
            }
            // Another block: the old job is over before the new one starts.
            self.mob_stop_breaking_by_id(mob_id);
        }
        let Some(state) = self.mob_break_target(mob_id, pos) else {
            return false;
        };
        self.mob_break_jobs.insert(
            mob_id,
            MobBreakJob {
                pos,
                drop,
                state,
                progress: 0.0,
                stage: -1,
            },
        );
        true
    }

    /// NCLR host call `mob_stop_breaking_block`'s game side (mob id resolved).
    /// True if a job was stopped and its crack removed.
    pub(in crate::game) fn mob_stop_breaking_by_id(&mut self, mob_id: u32) -> bool {
        let Some(job) = self.mob_break_jobs.remove(&mob_id) else {
            return false;
        };
        self.clear_mob_break_crack(mob_id, &job);
        true
    }

    /// Advance every mob's block-breaking job one server tick. A job that can
    /// no longer continue is dropped and its crack removed; one that reached
    /// progress 1 breaks its block through `MobEvent::BreakBlock`.
    pub(in crate::game) fn tick_mob_break_jobs(&mut self) -> Result<()> {
        if self.mob_break_jobs.is_empty() {
            return Ok(());
        }
        let ids: Vec<u32> = self.mob_break_jobs.keys().copied().collect();
        for mob_id in ids {
            let Some(job) = self.mob_break_jobs.remove(&mob_id) else {
                continue;
            };
            if self.mob_break_target(mob_id, job.pos) != Some(job.state) {
                self.clear_mob_break_crack(mob_id, &job);
                continue;
            }
            let Some((held, on_ground)) = self
                .mobs
                .iter()
                .find(|m| m.id == mob_id && !m.removed && m.alive())
                .map(|m| (m.extra.main_hand_stack().cloned(), m.on_ground))
            else {
                self.clear_mob_break_crack(mob_id, &job);
                continue;
            };
            let (name, requires_tool, hardness) = {
                let facts = self.res.facts();
                let facts = facts.get(job.state);
                (facts.name.clone(), facts.requires_tool, facts.hardness)
            };
            let per_tick = if hardness <= 0.0 {
                1.0
            } else {
                let harvest = self.items().has_correct_tool_for_drops(
                    held.as_ref(),
                    requires_tool,
                    &name,
                );
                let tool_speed = self.items().mining_speed(held.as_ref(), &name);
                let modifiers = DestroySpeedModifiers {
                    on_ground,
                    ..Default::default()
                };
                destroy_progress(hardness, harvest, destroy_speed(tool_speed, &modifiers))
            };
            if !per_tick.is_finite() || per_tick <= 0.0 {
                self.clear_mob_break_crack(mob_id, &job);
                continue;
            }
            let progress = job.progress + per_tick;
            if progress >= 1.0 {
                self.clear_mob_break_crack(mob_id, &job);
                self.handle_mob_events(vec![MobEvent::BreakBlock {
                    pos: job.pos,
                    drop: job.drop,
                    by: Some(mob_id),
                    breaker: None,
                }])?;
                continue;
            }
            let stage = ((progress * 10.0) as i32).clamp(0, 9);
            if stage != job.stage {
                self.server_destroy_block_progress(mob_id as i32, job.pos, stage);
            }
            self.mob_break_jobs.insert(
                mob_id,
                MobBreakJob {
                    progress,
                    stage,
                    ..job
                },
            );
        }
        Ok(())
    }
}