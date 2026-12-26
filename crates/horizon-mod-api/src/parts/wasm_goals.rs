//! Host side of wasm custom mob goal registration.
use super::*;

impl crate::WasmGoalsRegistrar for PartRegistrar {
    fn attach_wasm_goal(
        &mut self,
        entity: &str,
        kind: u32,
        priority: i32,
        target: bool,
        flags: crate::GoalFlags,
        every_tick: bool,
        interruptable: bool,
        name: &str,
    ) {
        if !self.mod_wasm {
            self.refused.push(format!(
                "{} attached wasm goal {name:?} from a native mod; use EntityPart::register_goals",
                self.mod_id
            ));
            return;
        }
        if !namespaced(entity) {
            self.refused.push(format!(
                "{} attached wasm goal {name:?} to {entity:?}, which is not a namespaced entity type id",
                self.mod_id
            ));
            return;
        }
        if self.wasm_goals.iter().any(|(attached, other)| {
            attached.as_ref() == entity && other.mod_id == self.mod_id && other.kind == kind
        }) {
            self.refused.push(format!(
                "{} attached wasm goal kind {kind} twice to {entity}", self.mod_id
            ));
            return;
        }
        let name: &'static str = Box::leak(name.to_owned().into_boxed_str());
        self.wasm_goals.push((
            entity.into(),
            crate::WasmGoalDecl {
                kind,
                priority,
                target,
                flags,
                every_tick,
                interruptable,
                name,
                mod_id: self.mod_id,
                mod_index: self.mod_index,
            },
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wasm_goal_registration_requires_wasm_and_namespaced_entity() {
        let mut wasm = PartRegistrar::new("test");
        wasm.mod_wasm = true;
        wasm.mod_id = "test";
        wasm.mod_index = 0;
        wasm.attach_wasm_goal("minecraft:zombie", 7, 3, false, crate::GoalFlags::LOOK, true, false, "Probe");
        assert_eq!(wasm.wasm_goals.len(), 1);
        let (entity, decl) = &wasm.wasm_goals[0];
        assert_eq!(entity.as_ref(), "minecraft:zombie");
        assert_eq!((decl.kind, decl.priority, decl.target), (7, 3, false));
        assert_eq!(decl.name, "Probe");
        assert_eq!(decl.mod_id, "test");
        assert!(decl.every_tick);
        assert!(!decl.interruptable);
        assert_eq!(decl.flags, crate::GoalFlags::LOOK);

        wasm.attach_wasm_goal("not-namespaced", 8, 1, false, crate::GoalFlags::NONE, false, true, "Bad");
        assert_eq!(wasm.wasm_goals.len(), 1);
        assert!(wasm.refused.last().unwrap().contains("not a namespaced entity type id"));

        // Duplicate kind for the same entity/mod is refused.
        wasm.attach_wasm_goal("minecraft:zombie", 7, 4, true, crate::GoalFlags::NONE, false, true, "Probe");
        assert_eq!(wasm.wasm_goals.len(), 1);
        assert!(wasm.refused.last().unwrap().contains("twice"));

        let mut native = PartRegistrar::new("native");
        native.mod_id = "native";
        native.attach_wasm_goal("minecraft:zombie", 0, 1, false, crate::GoalFlags::NONE, false, true, "Probe");
        assert!(native.wasm_goals.is_empty());
        assert!(native.refused.last().unwrap().contains("native mod"));
    }
}
