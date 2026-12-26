//! The `mob_projectile_launch` hook: a mob's AI is about to launch a projectile.

pub trait Hooks {
    /// A mob's AI is about to launch `projectile` into the server level, before
    /// it gets an entity id, before any enchantment spawn effect (`Flame`) and
    /// before `projectile_launch`: edit its fields, type or parameters, or set
    /// `cancel` to drop this shot. This is the pre-launch analogue of
    /// `EntityShootBowEvent` for arrows and extends to the other mob
    /// projectiles that enter through `launch_mob_projectile` (snowballs,
    /// fireballs, wither skulls, shulker bullets, llama spit, witch potions,
    /// etc.). `mob` is the shooting mob when its owner is still in this level,
    /// otherwise None; `weapon` is the bow or crossbow for a bow/crossbow shot.
    ///
    /// `projectile` is a `MobProjectile` snapshot. `position`, `velocity`,
    /// `yaw`, `pitch`, `fire_ticks` and `entity_type` apply to every kind;
    /// `critical`, `base_damage`, `pierce_level` apply to arrows (and
    /// `critical` to a mob's trident). Changing `entity_type` converts the shot
    /// to another supported vanilla projectile kind; an unchanged custom kind
    /// is preserved. Invalid edits (a non-finite number, a negative/non-finite
    /// base damage, or an unsupported changed type) are ignored and the
    /// original projectile still launches. With `cancel` set nothing enters the
    /// level (no entity id, no spawn particles, no `projectile_launch`); an
    /// earlier game-side option to skip the shot also skips this hook. A
    /// crossbow's charged firework rocket uses its separate rocket path and
    /// does not fire this hook. Server-side only. API @API:mob_projectile@.
    #[hook(
        side = "server",
        contract = "cancel",
        out = "cancel",
        neoforge = "EntityShootBowEvent (bow/crossbow only; no single NeoForge event for other mob projectiles)",
        cancellable = true
    )]
    fn mob_projectile_launch(
        mob: Option<EntityRef>,
        weapon: Option<&ItemStack>,
        projectile: &mut MobProjectile,
        cancel: &mut bool,
    );
}
