//! The `block_entity_render_filter` hook: block entity render cancellation by type and part.

pub trait Hooks {
    /// Before one part of a block entity is drawn: its model (`Body`), the mob a spawner
    /// displays inside itself (`SpawnerEntity`), or a beacon's beam (`BeaconBeam`). `kind`
    /// is the block entity type id (`minecraft:chest`, `minecraft:mob_spawner`,
    /// `minecraft:beacon`, ...); `pos` is the block's position. Cancel only that part:
    /// cancelling a spawner's `SpawnerEntity` keeps its cage, and cancelling a beacon's
    /// `BeaconBeam` keeps the beacon block. A cancelled body is left out of cached geometry
    /// too.
    #[hook(
        side = "client",
        contract = "cancel",
        out = "canceled",
        neoforge = "none (vanilla BlockEntityRenderer shouldRender/submit)",
        cancellable = true
    )]
    fn block_entity_render_filter();
}
