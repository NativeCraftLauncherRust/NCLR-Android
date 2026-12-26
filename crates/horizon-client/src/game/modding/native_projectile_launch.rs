//! Owner-created rotational launches, distinct from generic entity summoning.
use super::{Game, commands::Target};
use horizon_client::{
    items::ItemStack,
    projectiles::{Projectile, ProjectileKind},
};
use horizon_core::geometry::Vec3;
use mod_api::{Identifier, LivingRef, ProjectileRef};

impl Game<'_> {
    pub(super) fn spawn_projectile_from_rotation(
        &mut self,
        owner: LivingRef,
        entity_type: &Identifier,
        stack: &ItemStack,
        offset: f32,
        power: f32,
        inaccuracy: f32,
    ) -> Option<ProjectileRef> {
        if self.entity_ids_exhausted() {
            return None;
        }
        if self.remote.is_some() || ![offset, power, inaccuracy].into_iter().all(f32::is_finite) {
            return None;
        }
        let target = self.native_living_target(owner)?;
        if self
            .native_target_guest(target)
            .is_some_and(|guest| guest.dimension != self.dim.id())
        {
            return None;
        }
        // A stack whose `projectile_spawned` effects the engine cannot all
        // apply yet (arismoko/horizon#2670) is refused before anything is made or drawn,
        // rather than spawned without some of them.
        if !self.projectile_spawned_effects_applied(stack) {
            return None;
        }
        let mut carried = stack.clone();
        carried.count = 1;
        let kind = match entity_type.to_string().as_str() {
            "minecraft:snowball" => ProjectileKind::Snowball,
            "minecraft:egg" => ProjectileKind::Egg,
            "minecraft:ender_pearl" => ProjectileKind::EnderPearl,
            "minecraft:experience_bottle" => ProjectileKind::ExperienceBottle,
            "minecraft:wind_charge" => ProjectileKind::WindCharge,
            "minecraft:splash_potion" => ProjectileKind::Potion(Box::new(carried.clone()), false),
            "minecraft:lingering_potion" => ProjectileKind::Potion(Box::new(carried.clone()), true),
            "minecraft:arrow" => ProjectileKind::Arrow {
                base_damage: 2.0,
                critical: false,
                effect: None,
            },
            "minecraft:spectral_arrow" => ProjectileKind::Arrow {
                base_damage: 2.0,
                critical: false,
                effect: Some(("minecraft:glowing", 200)),
            },
            id => ProjectileKind::Thrown(horizon_client::projectiles::thrown_type(id)?),
        };
        let entity = owner.entity();
        let [x, y, z] = self.entity_eye_position(entity)?;
        let [yaw, pitch] = self.entity_rotation(entity)?;
        let motion = self.native_entity_known_speed(entity)?;
        let on_ground = self.entity_on_ground(entity)?;
        let ((who, uuid, guest), vehicle) = self.native_projectile_owner_fields(Some(entity))?;
        // WindChargeItem's factory uses eye height directly; the other
        // supported factories use ThrowableItemProjectile's widened 0.1F offset.
        let start_y = if matches!(&kind, ProjectileKind::WindCharge) {
            y
        } else {
            y - f64::from(0.1_f32)
        };
        let mut shot = Projectile::new(kind, Vec3::new(x, start_y, z), who);
        (shot.owner_uuid, shot.guest, shot.owner_vehicle) = (uuid, guest, vehicle);
        if shot.arrow.is_some() {
            // An arrow is made from its ammo as a bow's is: the stack's item is
            // the pickup item, its potion or spectral nature supplies the
            // effect, and its CAN_BREAK component becomes the break predicate.
            // The stack's own enchantments are applied after insertion by
            // `spawn_projectile`; no weapon is inferred from it.
            Self::arrow_from_ammo(stack, &mut shot);
            let arrow_owner = shot.owner;
            if let Some(state) = shot.arrow.as_mut() {
                // `AbstractArrow.setOwner`: a player owner makes the arrow
                // theirs to pick up; a mob's stays disallowed, as vanilla's.
                state.set_owner(arrow_owner);
            }
        }
        shot.shoot_from_rotation(pitch, yaw, offset, power, inaccuracy, motion, on_ground);
        shot.item = Some(carried);
        self.next_entity += 1;
        shot.id = self.next_entity;
        let id = shot.id;
        // The explicit owner may be an inactive guest: launch listeners must
        // see that player's identity, not the player currently swapped into Game.
        // Projectile.spawnProjectile: the spawn effects read the supplied
        // stack, whatever its count, and never change it.
        match target {
            t @ (Target::Player | Target::Guest(_)) => {
                self.for_player(t, |game| game.spawn_projectile(shot, stack))?
            }
            _ => self.spawn_projectile(shot, stack),
        };
        self.projectile(self.entity(id)?)
    }
}
