use super::*;
use std::cell::Cell;

thread_local! {
    static DISPATCHING: Cell<bool> = const { Cell::new(false) };
}

/// Guards against a listener emitting an event while an event is already on the stack.
struct Guard;
impl Drop for Guard {
    fn drop(&mut self) {
        DISPATCHING.with(|flag| flag.set(false));
    }
}

impl Game<'_> {
    /// Deliver a cross-mod event to every mod listening to `mod_event`, appending each
    /// listener's JSON response to `response` in mod order.
    pub(in crate::game) fn native_mod_event(&self, call: mod_api::__private::ModEventCall<'_>) {
        if DISPATCHING.with(|flag| flag.replace(true)) {
            return;
        }
        let _guard = Guard;
        mod_api::dispatch_mod_event(self, call);
    }
}
