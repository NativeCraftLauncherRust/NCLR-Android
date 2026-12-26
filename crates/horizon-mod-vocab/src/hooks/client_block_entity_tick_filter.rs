//! The `client_block_entity_tick_filter` hook: client-side block entity update cancellation.

pub trait Hooks {
    /// Before one block entity runs its client-side ticker or client animation tick.
    /// `kind` is the block's id (`minecraft:chest`, `minecraft:bell`, ...), and `x`, `y`,
    /// `z` are the block's position. Cancel to skip that block entity's client update for
    /// the tick; server-side block entity ticks and mod `block_entity_client_tick` hooks are
    /// left out for a cancelled ticker.
    #[hook(
        side = "client",
        contract = "cancel",
        out = "canceled",
        neoforge = "none (vanilla ClientLevel.tickBlockEntities)",
        cancellable = true
    )]
    fn client_block_entity_tick_filter();
}
