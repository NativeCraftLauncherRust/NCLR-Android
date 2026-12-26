//! The `client_entity_tick_filter` hook: client-side entity update cancellation.

pub trait Hooks {
    /// Before one client-side entity or player copy ticks its client animation and update
    /// logic. `entity_id` is the entity's network id, `kind` its namespaced entity type id
    /// (`minecraft:player` for players). Cancel to skip this entity's client tick for the
    /// tick, freezing its client-side animation/state; server simulation and the local
    /// player's own entity are unaffected.
    #[hook(
        side = "client",
        contract = "cancel",
        out = "canceled",
        neoforge = "none (vanilla ClientLevel.tickEntities)",
        cancellable = true
    )]
    fn client_entity_tick_filter();
}
