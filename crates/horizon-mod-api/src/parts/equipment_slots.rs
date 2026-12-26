//! Validation for the shared native and wasm equipment slot declarations.
use super::*;

impl EquipmentSlotsRegistrar for PartRegistrar {
    fn declare_equipment_slots(
        &mut self,
        id: &str,
        spec: EquipmentSlotSpec,
    ) -> Result<(), EquipmentSlotRegistrationError> {
        use EquipmentSlotRegistrationError as Error;

        let result = (|| {
            if mod_vocab::__private::parts_installation::parts_installed() {
                return Err(Error::Frozen);
            }
            let full = self
                .owned_declaration_id(id)
                .map_err(|_| Error::InvalidId)?;
            if spec.count == 0 || spec.count > equipment_slot_limits::MAX_EQUIPMENT_POSITIONS {
                return Err(Error::InvalidCount);
            }
            if self.equipment_slots.iter().any(|slot| slot.id == full) {
                return Err(Error::Duplicate);
            }
            if self.equipment_slots.len() >= equipment_slot_limits::MAX_EQUIPMENT_SLOTS {
                return Err(Error::Limit);
            }
            let used: u32 = self
                .equipment_slots
                .iter()
                .map(|slot| u32::from(slot.spec.count))
                .sum();
            if used + u32::from(spec.count)
                > equipment_slot_limits::MAX_EQUIPMENT_POSITIONS_PER_PLAYER
            {
                return Err(Error::Limit);
            }
            check_filter(&spec.accepts)?;
            self.equipment_slots.push(EquipmentSlotDeclaration {
                mod_id: self.mod_id.to_owned(),
                id: full,
                spec,
            });
            Ok(())
        })();
        if let Err(error) = &result {
            self.refused.push(format!(
                "mod {} equipment slot {id:?}: {error:?}",
                self.mod_id
            ));
        }
        result
    }
}

/// A tag name is an identifier with an optional `#`; an explicit set is a
/// non-empty, bounded, duplicate-free list of item identifiers. Existence of
/// a tag is a load-time check (item tags do not exist during registration).
fn check_filter(filter: &EquipmentSlotFilter) -> Result<(), EquipmentSlotRegistrationError> {
    use EquipmentSlotRegistrationError as Error;

    match filter {
        EquipmentSlotFilter::Tag(tag) => {
            let name = tag.strip_prefix('#').unwrap_or(tag);
            if crate::Identifier::parse_namespaced(name).is_none() {
                return Err(Error::InvalidFilter);
            }
            Ok(())
        }
        EquipmentSlotFilter::Items(items) => {
            if items.is_empty() || items.len() > equipment_slot_limits::MAX_FILTER_ITEMS {
                return Err(Error::InvalidFilter);
            }
            let mut seen = std::collections::BTreeSet::new();
            for item in items {
                if crate::Identifier::parse_namespaced(item).is_none() || !seen.insert(item) {
                    return Err(Error::InvalidFilter);
                }
            }
            Ok(())
        }
        // A filter variant added later is not one this engine can validate.
        _ => Err(Error::InvalidFilter),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use EquipmentSlotRegistrationError as Error;

    fn spec(count: u8) -> EquipmentSlotSpec {
        EquipmentSlotSpec {
            count,
            accepts: EquipmentSlotFilter::Tag("example:rings".to_owned()),
            drop_on_death: false,
            sync: true,
        }
    }

    #[test]
    fn equipment_slots_qualify_owned_ids_and_keep_the_spec() {
        let mut registrar = PartRegistrar::new("example");
        registrar
            .declare_equipment_slots("ring", spec(2))
            .expect("a bare path is qualified with the mod id");
        registrar
            .declare_equipment_slots(
                "example:amulet",
                EquipmentSlotSpec {
                    count: 1,
                    accepts: EquipmentSlotFilter::Items(vec![
                        "example:amulet".to_owned(),
                        "minecraft:emerald".to_owned(),
                    ]),
                    drop_on_death: true,
                    sync: false,
                },
            )
            .expect("a second slot in an owned namespace stands");
        assert_eq!(registrar.equipment_slots.len(), 2);
        let ring = &registrar.equipment_slots[0];
        assert_eq!(ring.mod_id, "example");
        assert_eq!(ring.id, "example:ring");
        assert_eq!(ring.spec, spec(2));
        assert_eq!(registrar.equipment_slots[1].id, "example:amulet");
        assert!(registrar.refused.is_empty());
    }

    #[test]
    fn equipment_slots_refuse_bad_ids_duplicates_and_bad_filters() {
        let mut registrar = PartRegistrar::new("example");
        registrar.declare_equipment_slots("ring", spec(1)).unwrap();
        assert_eq!(registrar.declare_equipment_slots("ring", spec(1)), Err(Error::Duplicate));
        for id in ["minecraft:ring", "other:ring", "example:", ":ring", "example:Ring"] {
            assert_eq!(
                registrar.declare_equipment_slots(id, spec(1)),
                Err(Error::InvalidId),
                "{id}"
            );
        }
        for filter in [
            EquipmentSlotFilter::Tag(String::new()),
            EquipmentSlotFilter::Tag("rings".to_owned()),
            EquipmentSlotFilter::Items(Vec::new()),
            EquipmentSlotFilter::Items(vec!["example:ring".to_owned(), "example:ring".to_owned()]),
            EquipmentSlotFilter::Items(vec!["Ring".to_owned()]),
        ] {
            let mut bad = spec(1);
            bad.accepts = filter;
            assert_eq!(
                registrar.declare_equipment_slots("belt", bad),
                Err(Error::InvalidFilter)
            );
        }
        registrar.declare_equipment_slots("belt", spec(1)).unwrap();
        registrar.declare_equipment_slots("cloak", spec(1)).unwrap();
        for slot in ["shirt", "glove", "hat", "bracelet", "shoe"] {
            registrar.declare_equipment_slots(slot, spec(1)).unwrap();
        }
        // Eight slots and eight positions are the bound; the ninth is refused.
        assert_eq!(
            registrar.declare_equipment_slots("ninth", spec(1)),
            Err(Error::Limit)
        );
        assert_eq!(registrar.equipment_slots.len(), 8);
        assert!(registrar
            .refused
            .iter()
            .all(|reason| reason.starts_with("mod example equipment slot ")));
    }

    #[test]
    fn equipment_slots_refuse_zero_and_oversized_counts() {
        let mut registrar = PartRegistrar::new("example");
        assert_eq!(
            registrar.declare_equipment_slots("ring", spec(0)),
            Err(Error::InvalidCount)
        );
        assert_eq!(
            registrar.declare_equipment_slots(
                "ring",
                spec(equipment_slot_limits::MAX_EQUIPMENT_POSITIONS + 1)
            ),
            Err(Error::InvalidCount)
        );
        assert!(registrar.equipment_slots.is_empty());
    }

    #[test]
    fn equipment_slots_refuse_more_than_eight_positions_per_player() {
        let mut registrar = PartRegistrar::new("example");
        registrar
            .declare_equipment_slots("ring", spec(equipment_slot_limits::MAX_EQUIPMENT_POSITIONS))
            .unwrap();
        assert_eq!(
            registrar.declare_equipment_slots("amulet", spec(1)),
            Err(Error::Limit)
        );
        assert_eq!(registrar.equipment_slots.len(), 1);
    }

    #[test]
    fn equipment_slots_refuse_another_mods_id() {
        let mut registrar = PartRegistrar::new("first");
        registrar.declare_equipment_slots("ring", spec(1)).unwrap();
        registrar.mod_id = "second";
        assert_eq!(
            registrar.declare_equipment_slots("first:ring", spec(1)),
            Err(Error::InvalidId)
        );
        registrar.declare_equipment_slots("ring", spec(1)).unwrap();
        assert_eq!(registrar.equipment_slots[1].id, "second:ring");
    }
}
