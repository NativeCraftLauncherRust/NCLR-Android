//! The mod behind an equipment slot host call.
//!
//! Native calls already have a dispatch-scope id. Wasm host imports do not,
//! so the generated import sets this for the two equipment slot methods from
//! the module whose frame is executing. The guard clears it on unwind too.

use std::cell::RefCell;

thread_local! {
    static CALLER: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Restores the previous caller when an equipment slot host call ends.
pub struct EquipmentCallerGuard(Option<String>);

impl Drop for EquipmentCallerGuard {
    fn drop(&mut self) {
        let previous = self.0.take();
        CALLER.with(|caller| *caller.borrow_mut() = previous);
    }
}

/// Mark the current thread as inside a wasm mod's equipment slot call.
#[doc(hidden)]
pub fn enter_equipment_caller(id: &str) -> EquipmentCallerGuard {
    let previous = CALLER.with(|caller| caller.borrow_mut().replace(id.to_owned()));
    EquipmentCallerGuard(previous)
}

/// The mod calling an equipment slot host method, if the engine knows it.
pub fn equipment_caller() -> Option<String> {
    CALLER.with(|caller| caller.borrow().clone())
        .or_else(|| crate::content::crash::current_native_mod().map(str::to_owned))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wasm_caller_guard_restores_the_previous_mod() {
        assert_eq!(equipment_caller(), None);
        {
            let _first = enter_equipment_caller("first");
            assert_eq!(equipment_caller().as_deref(), Some("first"));
            {
                let _second = enter_equipment_caller("second");
                assert_eq!(equipment_caller().as_deref(), Some("second"));
            }
            assert_eq!(equipment_caller().as_deref(), Some("first"));
        }
        assert_eq!(equipment_caller(), None);
    }
}
