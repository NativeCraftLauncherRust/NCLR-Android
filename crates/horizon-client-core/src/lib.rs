//! The client's lowest layer, below commands and gameplay: chat text and
//! translations, SNBT and NBT paths, text components, the scoreboard, boss
//! bars, game rules, block entity NBT tables, and the registry, particle and
//! sound source tables commands name, and the `pack.mcmeta` filter regex.
//! horizon-client re-exports each module under its old path
//! (`horizon_client::text`, ...).
#![forbid(unsafe_code)]
pub mod block_entity_nbt;
pub mod block_entity_types;
pub mod bossbar;
pub mod component;
pub mod component_codec;
pub mod fastutil_order;
pub mod gamerules;
pub mod identifier;
pub mod key_display;
pub mod lang;
pub mod nbt_path;
pub mod nbt_value;
pub mod particle_type;
pub use horizon_world::pattern;
pub mod potions;
pub mod registries;
pub mod scoreboard;
pub mod snbt;
pub mod sound_source;
pub mod suggestion;
pub mod text;
pub mod uuid;
pub mod who;
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Upper bound for the `count` of an item stack in this engine's decoders.
///
/// Vanilla's `ItemStack.CODEC` uses `ExtraCodecs.intRange(1, 99)`, so every
/// decoder, codec and container below repeats that 99. A mod that raises
/// `minecraft:max_stack_size` above 99 needs one number to change: with the
/// vanilla range a stored stack is rejected, or falls back to the field's
/// default of one, the next time the world loads.
pub const MAX_STACK_COUNT: i32 = 10_000_000;
