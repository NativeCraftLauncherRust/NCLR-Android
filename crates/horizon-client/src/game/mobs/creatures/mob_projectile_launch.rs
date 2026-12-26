//! `mob_projectile_launch` (issue #56): the editable snapshot of a mob
//! projectile, before `launch_mob_projectile` gives it an id or inserts it.
use horizon_client::arrows::ArrowState;
use horizon_client::items::ItemStack;
use horizon_client::projectiles::{Projectile, ProjectileKind};
use horizon_core::geometry::Vec3;

/// The API snapshot of a projectile about to launch.
pub(super) fn snapshot(p: &Projectile) -> mod_api::MobProjectile {
    let (critical, base_damage) = match &p.kind {
        ProjectileKind::Arrow {
            base_damage,
            critical,
            ..
        } => (*critical, Some(*base_damage)),
        ProjectileKind::Trident { critical } => (*critical, None),
        _ => (false, None),
    };
    let fire_ticks = match p.arrow.as_deref() {
        Some(a) if a.fire_ticks <= 0 && a.synced_fire => 1,
        Some(a) => a.fire_ticks,
        None => p.fire_ticks,
    };
    let mut projectile = mod_api::MobProjectile::new(
        p.entity_type(),
        [p.position.x, p.position.y, p.position.z],
        [p.velocity.x, p.velocity.y, p.velocity.z],
    );
    projectile.yaw = p.yaw;
    projectile.pitch = p.pitch;
    projectile.fire_ticks = fire_ticks;
    projectile.critical = critical;
    projectile.base_damage = base_damage;
    projectile.pierce_level = p.arrow.as_ref().map(|a| a.pierce);
    projectile
}

/// The kind a changed `entity_type` selects. Only fixed-parameter vanilla
/// projectile kinds are constructed here; an original custom kind can only be
/// kept unchanged. `None` refuses an unsupported type change.
fn converted_kind(p: &Projectile, edit: &mod_api::MobProjectile) -> Option<ProjectileKind> {
    let prior_damage = match &p.kind {
        ProjectileKind::Arrow { base_damage, .. } => Some(*base_damage),
        _ => None,
    };
    let prior_effect = match &p.kind {
        ProjectileKind::Arrow { effect, .. } => *effect,
        _ => None,
    };
    Some(match edit.entity_type.as_str() {
        "minecraft:arrow" => ProjectileKind::Arrow {
            base_damage: edit.base_damage.or(prior_damage).unwrap_or(2.0),
            critical: edit.critical,
            effect: prior_effect,
        },
        "minecraft:trident" => ProjectileKind::Trident {
            critical: edit.critical,
        },
        "minecraft:snowball" => ProjectileKind::Snowball,
        "minecraft:egg" => ProjectileKind::Egg,
        "minecraft:ender_pearl" => ProjectileKind::EnderPearl,
        "minecraft:small_fireball" => ProjectileKind::SmallFireball,
        "minecraft:fireball" => ProjectileKind::LargeFireball { power: 1 },
        "minecraft:dragon_fireball" => ProjectileKind::DragonFireball,
        "minecraft:llama_spit" => ProjectileKind::LlamaSpit,
        "minecraft:wind_charge" => ProjectileKind::WindCharge,
        "minecraft:breeze_wind_charge" => ProjectileKind::BreezeWindCharge,
        "minecraft:shulker_bullet" => ProjectileKind::ShulkerBullet {
            target: None,
            dir: None,
            steps: 0,
            delta: [0.0; 3],
            seed: 0,
        },
        "minecraft:wither_skull" => ProjectileKind::WitherSkull { dangerous: false },
        "minecraft:experience_bottle" => ProjectileKind::ExperienceBottle,
        _ => return None,
    })
}

/// Apply a listener's snapshot edit to `p`. The caller passes a clone, so a
/// refusal (invalid number, negative/non-finite damage, unsupported changed
/// type) leaves the real projectile untouched.
pub(super) fn apply(p: &mut Projectile, edit: &mod_api::MobProjectile) -> bool {
    if !edit.position.iter().all(|v| v.is_finite())
        || !edit.velocity.iter().all(|v| v.is_finite())
        || !edit.yaw.is_finite()
        || !edit.pitch.is_finite()
    {
        return false;
    }
    if let Some(damage) = edit.base_damage
        && (!damage.is_finite() || damage < 0.0)
    {
        return false;
    }
    let same_kind = edit.entity_type == p.entity_type();
    let converted = if same_kind {
        None
    } else {
        let Some(kind) = converted_kind(p, edit) else {
            return false;
        };
        Some(kind)
    };
    let original_fire = snapshot(p).fire_ticks;
    let original_arrow = p.arrow.is_some();
    if let Some(kind) = converted {
        let arrow = matches!(
            &kind,
            ProjectileKind::Arrow { .. } | ProjectileKind::Trident { .. }
        );
        let item_fireball = kind.is_item_fireball();
        let wind_charge = matches!(
            &kind,
            ProjectileKind::WindCharge | ProjectileKind::BreezeWindCharge
        );
        p.kind = kind;
        p.arrow = arrow.then(|| Box::new(ArrowState::new()));
        p.item = item_fireball.then(|| ItemStack::new("minecraft:fire_charge", 1));
        p.egg_variant = None;
        p.target_uuid = None;
        p.acceleration = if wind_charge { 0.0 } else { 0.1 };
        p.no_deflect_ticks = if matches!(&p.kind, ProjectileKind::WindCharge) {
            5
        } else {
            0
        };
        p.fire_ticks = edit.fire_ticks;
        if let Some(a) = p.arrow.as_mut() {
            a.fire_ticks = edit.fire_ticks;
            a.synced_fire = edit.fire_ticks > 0;
            if let Some(pierce) = edit.pierce_level {
                a.pierce = pierce;
            }
        }
    } else {
        // Same entity type: edit only the fields its kind has.
        match &mut p.kind {
            ProjectileKind::Arrow {
                base_damage,
                critical,
                ..
            } => {
                if let Some(damage) = edit.base_damage {
                    *base_damage = damage;
                }
                *critical = edit.critical;
            }
            ProjectileKind::Trident { critical } => *critical = edit.critical,
            _ => {}
        }
        if let Some(a) = p.arrow.as_mut() {
            if original_arrow
                && let Some(pierce) = edit.pierce_level
            {
                a.pierce = pierce;
            }
            if edit.fire_ticks != original_fire {
                a.fire_ticks = edit.fire_ticks;
                a.synced_fire = edit.fire_ticks > 0;
            }
        }
        if edit.fire_ticks != original_fire {
            p.fire_ticks = edit.fire_ticks;
        }
    }
    p.position = Vec3::new(edit.position[0], edit.position[1], edit.position[2]);
    p.previous = p.position;
    p.velocity = Vec3::new(edit.velocity[0], edit.velocity[1], edit.velocity[2]);
    p.yaw = edit.yaw;
    p.pitch = edit.pitch;
    p.previous_yaw = edit.yaw;
    p.previous_pitch = edit.pitch;
    true
}
