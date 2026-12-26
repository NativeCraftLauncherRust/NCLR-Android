//! The `entity_shadows` hook: the vanilla round entity shadow switch.

pub trait Hooks {
    /// Before the vanilla round entity shadow pass is built for a frame. Cancel to skip every
    /// vanilla round shadow (mobs, players, item entities and other shadow-casting entities)
    /// while keeping the entities themselves and shader-pack shadow-map passes unchanged.
    #[hook(
        side = "client",
        contract = "cancel",
        out = "canceled",
        neoforge = "none (vanilla EntityRenderer shadows)",
        cancellable = true
    )]
    fn entity_shadows();
}
