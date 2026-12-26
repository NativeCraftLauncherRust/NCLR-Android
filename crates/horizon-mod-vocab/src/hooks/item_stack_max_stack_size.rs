//! The `item_stack_max_stack_size` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The maximum stack size for a specific item stack in a menu. Global two-sided
    /// hook (`side = "both"`): it affects client menus and the integrated/LAN server's
    /// authoritative menu operations alike, so both sides agree on merge and fit limits.
    /// `stack` is the item stack being queried. `max_stack` arrives with
    /// the stack's or item's maximum (vanilla 1-99; a modded item may carry more).
    /// A listener may change `max_stack` to override the limit for this stack,
    /// including raising it past vanilla's 99 up to 10,000,000; the result is
    /// clamped to 1..=10,000,000.
    /// It is asked wherever menu stacks merge or fit, possibly many times per
    /// click, so answer fast. Unlike `can_fit_inside_container_items`, this is a
    /// global hook, not an item-part hook: every listener sees every queried stack.
    /// Diverges from upstream: new hook.
    #[hook(
        side = "both",
        contract = "listen",
        context = "loop",
        cancellable = false,
        target = "horizon_client_lib::menu::max_stack::native_item_stack_max_stack_size"
    )]
    fn item_stack_max_stack_size();
}
