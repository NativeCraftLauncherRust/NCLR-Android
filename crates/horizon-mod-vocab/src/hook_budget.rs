//! The budget clock behind `hook_budget_remaining`: a thread-local deadline the
//! wasm runtime sets around a guest call.
//!
//! Native mods have no epoch budget, so they see `None`. The client host method
//! `hook_budget_remaining` reads this clock and answers milliseconds left.

use std::cell::Cell;
use std::time::{Duration, Instant};

thread_local! {
    static DEADLINE: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Starts this thread's budgeted call: `remaining` until the deadline. Called by the
/// wasm runtime at the outermost guest call, before it runs any hook.
#[doc(hidden)]
pub fn set_hook_budget(remaining: Duration) {
    DEADLINE.with(|deadline| deadline.set(Some(Instant::now() + remaining)));
}

/// Ends this thread's budgeted call. Called by the wasm runtime when the outermost
/// guest call returns, however it returns.
#[doc(hidden)]
pub fn clear_hook_budget() {
    DEADLINE.with(|deadline| deadline.set(None));
}

/// What is left of this thread's guest-call budget, or `None` outside a budgeted
/// wasm call (a native mod, or an engine callback that is not a guest's hook).
pub fn hook_budget_remaining() -> Option<Duration> {
    DEADLINE.with(|deadline| {
        deadline
            .get()
            .map(|deadline| deadline.saturating_duration_since(Instant::now()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_counts_down_and_clears() {
        assert_eq!(hook_budget_remaining(), None, "nothing set yet");
        set_hook_budget(Duration::from_millis(500));
        let left = hook_budget_remaining().expect("a budgeted call");
        assert!(
            left <= Duration::from_millis(500) && left > Duration::from_millis(400),
            "500 ms budget reports {left:?}"
        );
        clear_hook_budget();
        assert_eq!(hook_budget_remaining(), None, "cleared");
        set_hook_budget(Duration::ZERO);
        assert_eq!(
            hook_budget_remaining(),
            Some(Duration::ZERO),
            "an exhausted budget is zero, not None"
        );
        clear_hook_budget();
    }
}
