//! Mod-declared equipment slots (a ring, an amulet, a belt) on a player.
//!
//! A mod declares slots here and owns the screen that fills them. The engine
//! keeps the worn stacks in the player's attachment store and resolves their
//! attribute modifiers; neither is a container or a vanilla armour slot.

use super::*;
use crate::content::attached_storage::{StackList, ITEM_STACKS};
use crate::{AttachmentType, ItemResource};

/// The attachment holding worn stacks that stay with a player on death
/// (`drop_on_death = false`, a ProjectE ring). Its indices are the flat
/// declaration order; only the positions belonging to kept slots are used.
pub static EQUIPMENT_SLOTS_KEEP: AttachmentType<StackList<ItemResource>> = AttachmentType {
    namespace: "horizon",
    name: "equipment_slots_keep",
    default: Vec::new,
    codec: Some(ITEM_STACKS),
    copy_on_death: true,
    sync: true,
};

/// The attachment holding worn stacks that drop on death
/// (`drop_on_death = true`). It uses the same flat index layout as
/// [`EQUIPMENT_SLOTS_KEEP`]; the slot's declaration decides which one a
/// position lives in.
pub static EQUIPMENT_SLOTS_DROP: AttachmentType<StackList<ItemResource>> = AttachmentType {
    namespace: "horizon",
    name: "equipment_slots_drop",
    default: Vec::new,
    codec: Some(ITEM_STACKS),
    copy_on_death: false,
    sync: true,
};

/// The attachment a declaration's worn stacks live in.
pub fn equipment_attachment(
    declaration: &EquipmentSlotDeclaration,
) -> &'static AttachmentType<StackList<ItemResource>> {
    if declaration.spec.drop_on_death {
        &EQUIPMENT_SLOTS_DROP
    } else {
        &EQUIPMENT_SLOTS_KEEP
    }
}

/// The bounds for declared equipment slots, shared by the registrar, the
/// later storage/attribute code and the tests.
// exhaustive: these are the whole Tier 1 bound set
pub mod equipment_limits {
    /// The most distinct equipment slot ids a player may have, across mods.
    pub const MAX_EQUIPMENT_SLOTS: usize = 8;
    /// The most positions one declared slot may offer.
    pub const MAX_EQUIPMENT_POSITIONS: u8 = 8;
    /// The most worn positions a player may have in total, across slots.
    pub const MAX_EQUIPMENT_POSITIONS_PER_PLAYER: u32 = 8;
    /// The most explicit item ids one slot's filter may list.
    pub const MAX_FILTER_ITEMS: usize = 256;
}

/// What a declared equipment slot accepts, as its declaring mod wrote it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub enum EquipmentSlotFilter {
    /// An item tag (`example:rings` or `#example:rings`). The name is checked
    /// as an identifier at registration; whether the tag exists is checked
    /// when item tags are loaded, so a renamed datapack tag cannot silently
    /// become an empty slot.
    Tag(String),
    /// An explicit set of item ids, each `namespace:path`.
    Items(Vec<String>),
}

/// A mod's ask for one equipment slot.
#[derive(Clone, Debug, PartialEq, Eq)]
#[derive(horizon_mod_api_macros::Wire)]
pub struct EquipmentSlotSpec {
    /// How many items of this slot a player may wear at once, 1 to
    /// [`equipment_limits::MAX_EQUIPMENT_POSITIONS`].
    pub count: u8,
    /// Which items may be worn in it.
    pub accepts: EquipmentSlotFilter,
    /// Whether the worn stacks drop when the player dies (`false` keeps them,
    /// as a ProjectE ring does).
    pub drop_on_death: bool,
    /// Whether the owning player's client is sent what is worn.
    pub sync: bool,
}

/// A validated equipment slot declaration as the engine reads it.
#[derive(Clone, Debug)]
// exhaustive: only registration builds it; the game reads it
#[derive(horizon_mod_api_macros::Wire)]
pub struct EquipmentSlotDeclaration {
    /// The declaring mod's id: the first key of the catalog's sort order.
    pub mod_id: String,
    /// The slot's namespaced id (`example:ring`).
    pub id: String,
    /// The validated ask.
    pub spec: EquipmentSlotSpec,
}

/// The equipment slots mods declared, in registration order.
pub fn equipment_slot_declarations() -> &'static [EquipmentSlotDeclaration] {
    installed().map_or(&[], |installed| &installed.equipment_slots)
}

/// The one declaration of `id`, if a mod declared it.
pub fn equipment_slot_declaration(id: &str) -> Option<&'static EquipmentSlotDeclaration> {
    equipment_slot_declarations().iter().find(|slot| slot.id == id)
}

/// The first flat index of declaration `at`, counting every position of the
/// declarations before it. The declaration table is frozen at registration,
/// so the layout stays stable for the life of the process.
pub fn equipment_slot_base(at: usize) -> u32 {
    equipment_slot_declarations()[..at]
        .iter()
        .map(|slot| u32::from(slot.spec.count))
        .sum()
}

/// Why a mod's equipment slot declaration was refused
/// ([`EquipmentSlotsRegistrar::declare_equipment_slots`]).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub enum EquipmentSlotRegistrationError {
    /// The id is malformed or in a namespace the declaring mod does not own.
    InvalidId,
    /// Another declaration already covers the id.
    Duplicate,
    /// `count` is zero or above [`equipment_limits::MAX_EQUIPMENT_POSITIONS`].
    InvalidCount,
    /// The filter is empty, names a malformed id, or names too many items.
    InvalidFilter,
    /// Declaring another slot would pass the per-player bound.
    Limit,
    /// The declarations are frozen; registration has already ended.
    Frozen,
}

/// Registration of extra player equipment slots
/// ([`Registrar::declare_equipment_slots`](EquipmentSlotsRegistrar::declare_equipment_slots)).
pub trait EquipmentSlotsRegistrar {
    /// Declare an equipment slot owned by this mod. `id` may be a bare path
    /// (`ring`, qualified with the mod's id) or a full id in one of the
    /// manifest's owned namespaces (`example:ring`). `count` is the number of
    /// positions a player may fill, `accepts` is the item tag or explicit item
    /// set that may be worn, `drop_on_death` decides whether death drops the
    /// stacks, and `sync` sends the worn stacks to the owning player's client.
    ///
    /// The declarations of all mods join one table. An unowned or malformed id,
    /// a duplicate, a `count` of zero or above the per-slot bound, a filter with
    /// no entries or a malformed id, a declaration past the frozen registration
    /// phase, or one that would put a player past the slot/position bounds
    /// refuses naming the mod. A tag's existence is not checked here: item
    /// tags are loaded after registration, and the load reports an unknown tag
    /// rather than treating it as one that accepts nothing.
    fn declare_equipment_slots(
        &mut self,
        id: &str,
        spec: EquipmentSlotSpec,
    ) -> Result<(), EquipmentSlotRegistrationError>;
}
