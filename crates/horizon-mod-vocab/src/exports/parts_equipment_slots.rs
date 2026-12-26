//! Exports of `crate::parts` items defined in `parts/equipment_slots.rs`.
pub use parts::equipment_limits as equipment_slot_limits;
pub use parts::{EquipmentSlotFilter, EquipmentSlotRegistrationError, EquipmentSlotSpec};
mod __private {
    pub use crate::parts::{EquipmentSlotDeclaration, equipment_slot_declarations};
}
pub use parts::{
    EQUIPMENT_SLOTS_DROP, EQUIPMENT_SLOTS_KEEP, equipment_attachment, equipment_slot_base,
    equipment_slot_declaration,
};
