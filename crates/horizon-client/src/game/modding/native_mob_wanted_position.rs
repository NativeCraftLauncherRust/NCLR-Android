//! Direct move-control wishes, independent of navigation and terrain availability.
use super::{Game, commands::Target};
use mod_api::{MobRef, WantedPositionError};

impl Game<'_> {
    pub(super) fn mob_set_wanted_position(
        &mut self,
        mob: MobRef,
        at: [f64; 3],
        speed: f64,
    ) -> Result<bool, WantedPositionError> {
        if at.iter().any(|v| !v.is_finite()) {
            return Err(WantedPositionError::NonFinitePosition);
        }
        if !speed.is_finite() {
            return Err(WantedPositionError::NonFiniteSpeed);
        }
        let Some(Target::Mob(id)) = self.native_entity_target(mob.entity()) else {
            return Ok(false);
        };
        let Some(mob) = self.mobs.iter_mut().find(|m| m.id == id && !m.removed) else {
            return Ok(false);
        };
        mob.ai.mov.set_wanted(at[0], at[1], at[2], speed);
        Ok(true)
    }

    pub(super) fn mob_wanted_position(&self, mob: MobRef) -> Option<[f64; 3]> {
        let Target::Mob(id) = self.native_entity_target(mob.entity())? else {
            return None;
        };
        Some(
            self.mobs
                .iter()
                .find(|m| m.id == id && !m.removed)?
                .ai
                .mov
                .wanted,
        )
    }

    pub(super) fn mob_speed_modifier(&self, mob: MobRef) -> Option<f64> {
        let Target::Mob(id) = self.native_entity_target(mob.entity())? else {
            return None;
        };
        Some(
            self.mobs
                .iter()
                .find(|m| m.id == id && !m.removed)?
                .ai
                .mov
                .speed_modifier,
        )
    }

    /// A Bat's vanilla `targetPosition` (`extra.positions[0]`), read directly from the
    /// field `Bat.customServerAiStep` uses. None for every other species.
    pub(super) fn mob_bat_target(&self, mob: MobRef) -> Option<[i32; 3]> {
        let Target::Mob(id) = self.native_entity_target(mob.entity())? else {
            return None;
        };
        let m = self.mobs.iter().find(|m| m.id == id && !m.removed)?;
        if m.species() != horizon_client::mobs::Species::Bat {
            return None;
        }
        m.extra.positions.first().copied()
    }

    /// Write a Bat's vanilla `targetPosition` field (Some) or clear it (None). Only the Bat
    /// species is accepted; out-of-range block coordinates are refused before borrowing.
    pub(super) fn mob_set_bat_target(&mut self, mob: MobRef, at: Option<[i32; 3]>) -> bool {
        if at.is_some_and(|at| at.iter().any(|&v| v < -2_000_000_000 || v > 2_000_000_000)) {
            return false;
        }
        let Some(Target::Mob(id)) = self.native_entity_target(mob.entity()) else {
            return false;
        };
        let Some(m) = self.mobs.iter_mut().find(|m| m.id == id && !m.removed) else {
            return false;
        };
        if m.species() != horizon_client::mobs::Species::Bat {
            return false;
        }
        m.extra.positions.clear();
        if let Some(at) = at {
            m.extra.positions.push(at);
        }
        true
    }
}
