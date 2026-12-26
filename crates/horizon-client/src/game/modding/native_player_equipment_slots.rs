//! The declared equipment slots a mod wears on a player, kept in the player's
//! attachments. The flat index comes from the frozen declaration order.

use super::{Game, api_values::{TryIntoApi, TryIntoEngine}, transactions};
use horizon_client::items::ItemStack;
use mod_api::{
    AttachmentAccess, AttachmentHost, EquipmentSlotFilter, Holder, ItemResource, PlayerDataRefusal,
    PlayerRef, StackList, StackWriteError, StackedResource,
    __private::{EquipmentSlotDeclaration, equipment_slot_declarations},
    equipment_attachment, equipment_slot_base, equipment_slot_declaration,
};

fn flat_index(declaration: &EquipmentSlotDeclaration, slot: &str, index: u32) -> Result<usize, PlayerDataRefusal> {
    let last = u32::from(declaration.spec.count);
    if index >= last {
        return Err(PlayerDataRefusal::EquipmentSlotIndex {
            slot: slot.to_owned(),
            index,
            last: last - 1,
        });
    }
    let at = equipment_slot_declarations()
        .iter()
        .position(|known| known.id == slot)
        .ok_or_else(|| PlayerDataRefusal::UnknownEquipmentSlot {
            slot: slot.to_owned(),
        })?;
    Ok(equipment_slot_base(at) as usize + index as usize)
}

fn stack_at(
    game: &mut Game<'_>,
    player: PlayerRef,
    declaration: &EquipmentSlotDeclaration,
    flat: usize,
) -> Option<ItemStack> {
    let list: StackList<ItemResource> = equipment_attachment(declaration)
        .get_existing(game.attachments(), Holder::Player(player.uuid()))
        .ok()??;
    let (resource, count) = list.get(flat)?.as_ref()?;
    resource
        .to_stack(*count)?
        .try_into_engine(game.items())
        .ok()
}

/// Whether `stack` passes a declared filter in the current world's tags.
fn accepts(
    game: &mut Game<'_>,
    declaration: &EquipmentSlotDeclaration,
    stack: &ItemStack,
) -> bool {
    let id: Option<&str> = Some(stack.item.as_ref());
    match &declaration.spec.accepts {
        EquipmentSlotFilter::Tag(tag) => {
            let Some(id) = id else { return false; };
            let Some(entry) = game.registry_entry("minecraft:item", id) else {
                return false;
            };
            game.registry_entry_in_tag(&entry, tag.as_str().strip_prefix('#').unwrap_or(tag.as_str())) == Some(true)
        }
        EquipmentSlotFilter::Items(items) => id.is_some_and(|id| {
            items
                .iter()
                .any(|candidate| candidate.as_str().strip_prefix('#').unwrap_or(candidate.as_str()) == id)
        }),
        _ => false,
    }
}

impl Game<'_> {
    /// `player_equipment_slot`: one declared position of an online player, server-side.
    pub(super) fn player_equipment_slot(
        &mut self,
        player: PlayerRef,
        slot: &str,
        index: u32,
    ) -> Option<Option<ItemStack>> {
        let declaration = equipment_slot_declaration(slot)?;
        if mod_api::__private::equipment_caller().as_deref() != Some(declaration.mod_id.as_str()) {
            return None;
        }
        let flat = flat_index(declaration, slot, index).ok()?;
        Some(stack_at(self, player, declaration, flat))
    }

    /// `player_set_equipment_slot`: wear a stack, or empty a position, in a declared slot.
    pub(super) fn player_set_equipment_slot(
        &mut self,
        player: PlayerRef,
        slot: &str,
        index: u32,
        stack: Option<ItemStack>,
    ) -> Result<(), PlayerDataRefusal> {
        let declaration = equipment_slot_declaration(slot).ok_or_else(|| {
            PlayerDataRefusal::UnknownEquipmentSlot {
                slot: slot.to_owned(),
            }
        })?;
        if mod_api::__private::equipment_caller().as_deref() != Some(declaration.mod_id.as_str()) {
            return Err(PlayerDataRefusal::EquipmentSlotOwner {
                slot: slot.to_owned(),
            });
        }
        let flat = flat_index(declaration, slot, index)?;
        self.player_write_gate(player)?;
        let stack = stack.filter(|stack| stack.count > 0);
        if let Some(held) = &stack {
            if !accepts(self, declaration, held) {
                return Err(PlayerDataRefusal::EquipmentSlotFilter {
                    slot: slot.to_owned(),
                });
            }
            let api_stack = held
                .try_into_api()
                .map_err(|error| PlayerDataRefusal::Stack(error.into_write_error()))?;
            let resource = ItemResource::of(&api_stack);
            let host: &mut dyn mod_api::ServerHost = self;
            let limit = resource.limit(host, held.count);
            if held.count > limit {
                return Err(StackWriteError::CountExceeded { maximum: limit }.into());
            }
        }

        let attachment = equipment_attachment(declaration);
        let holder = Holder::Player(player.uuid());
        let mut list = attachment
            .get(self.attachments(), holder)
            .map_err(|_| PlayerDataRefusal::Stale)?;
        if list.len() <= flat {
            list.resize(flat + 1, None);
        }
        if let Some(held) = &stack {
            let api_stack = held
                .try_into_api()
                .map_err(|error| PlayerDataRefusal::Stack(error.into_write_error()))?;
            list[flat] = Some((ItemResource::of(&api_stack), held.count));
        } else {
            list[flat] = None;
        }
        attachment
            .set(self.attachments(), holder, list)
            .map_err(|_| PlayerDataRefusal::Stale)?;
        // The commit fires onEquip / livingEquipmentChange and recomputes the
        // player's attribute map once, as a vanilla armour swap does.
        self.after_commit(transactions::After::PlayerEquip(
            player.uuid(),
            slot.to_owned(),
            stack,
        ));
        Ok(())
    }

    /// `client_equipment_slot`: the server's copy for the local player's client.
    pub(super) fn client_equipment_slot(
        &mut self,
        player: PlayerRef,
        slot: &str,
        index: u32,
    ) -> Option<Option<ItemStack>> {
        // A client can only resolve its own player; other players have no copy.
        self.player(player.uuid())?;
        let declaration = equipment_slot_declaration(slot)?;
        if mod_api::__private::equipment_caller().as_deref() != Some(declaration.mod_id.as_str()) {
            return None;
        }
        let flat = flat_index(declaration, slot, index).ok()?;
        let holder = Holder::Player(player.uuid());
        let attachment = equipment_attachment(declaration);
        let map = AttachmentHost::attachments(self, holder, AttachmentAccess::Existing).ok()?;
        let entry = map.entry(attachment.namespace, attachment.name).ok()??;
        let list = entry.read(attachment).ok()?;
        let (resource, count) = list.get(flat)?.as_ref()?;
        Some(
            resource
                .to_stack(*count)?
                .try_into_engine(self.items())
                .ok(),
        )
    }
}
