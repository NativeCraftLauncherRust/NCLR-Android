//! The editable projectile a mob or its AI is about to launch (`mob_projectile_launch`).

/// A mob's projectile before it enters the level, as `mob_projectile_launch`
/// shows and lets a listener edit it.
///
/// An arrow's `fire_ticks` includes a Flame-enchanted or wither-skeleton
/// arrow's existing burn time; `critical`, `base_damage` and `pierce_level`
/// are meaningful for an arrow (and `critical` for a mob's trident). Other
/// projectile kinds ignore them. Changing `entity_type` converts the shot:
/// the supported vanilla targets are `minecraft:arrow`, `minecraft:trident`,
/// `minecraft:snowball`, `minecraft:egg`, `minecraft:ender_pearl`,
/// `minecraft:small_fireball`, `minecraft:fireball`,
/// `minecraft:dragon_fireball`, `minecraft:llama_spit`,
/// `minecraft:wind_charge`, `minecraft:breeze_wind_charge`,
/// `minecraft:shulker_bullet`, `minecraft:wither_skull` and
/// `minecraft:experience_bottle`. An unchanged custom projectile type is
/// preserved. A new arrow starts with an empty arrow state, no enchantment
/// bonus and `base_damage` from this value (2.0 when left `None`); a new
/// non-arrow does not keep arrow-only state. The weapon stack is read-only
/// and available as the hook's `weapon` argument.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub struct MobProjectile {
    /// The projectile entity type id, e.g. `minecraft:arrow`.
    pub entity_type: String,
    /// The initial position, in blocks.
    pub position: [f64; 3],
    /// The initial motion, in blocks per tick.
    pub velocity: [f64; 3],
    /// Yaw in degrees.
    pub yaw: f32,
    /// Pitch in degrees.
    pub pitch: f32,
    /// Remaining fire ticks (wither-skeleton/Flame arrows start at 2000).
    pub fire_ticks: i32,
    /// `AbstractArrow.isCritArrow` for an arrow, or the trident's critical
    /// flag; ignored for other kinds. Changing to an arrow uses this value.
    pub critical: bool,
    /// `AbstractArrow.getBaseDamage` for an arrow; `None` keeps the current
    /// arrow damage (2.0 when converting another kind to an arrow), and is
    /// ignored for other kinds.
    pub base_damage: Option<f64>,
    /// `AbstractArrow.getPierceLevel` for an arrow; `None` keeps the current
    /// value (0 when converting another kind to an arrow), and is ignored for
    /// other kinds.
    pub pierce_level: Option<u8>,
}

impl MobProjectile {
    /// A projectile of `entity_type` starting at `position` with `velocity`
    /// (in blocks per tick), zero rotation and fire ticks, not critical, with
    /// no base damage or pierce level override. The launched snapshot starts
    /// from the engine's actual values; this constructs a detached value for
    /// tests or for a listener building a replacement.
    pub fn new(
        entity_type: impl Into<String>,
        position: [f64; 3],
        velocity: [f64; 3],
    ) -> Self {
        Self {
            entity_type: entity_type.into(),
            position,
            velocity,
            yaw: 0.0,
            pitch: 0.0,
            fire_ticks: 0,
            critical: false,
            base_damage: None,
            pierce_level: None,
        }
    }

    /// Whether this is an arrow or a mob's trident (the arrow-family kinds
    /// whose `critical`, `base_damage` and `pierce_level` apply).
    pub fn is_arrow(&self) -> bool {
        matches!(
            self.entity_type.as_str(),
            "minecraft:arrow" | "minecraft:trident"
        )
    }
}
