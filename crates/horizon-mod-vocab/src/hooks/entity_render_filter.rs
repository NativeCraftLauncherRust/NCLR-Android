//! The `entity_render_filter` hook: per-entity render cancellation and forced rendering.

pub trait Hooks {
    /// Before an entity is drawn this frame, with its network `entity_id` and namespaced
    /// `kind` (its entity type id, such as `minecraft:zombie`). Set `action` to
    /// `EntityRenderAction::Skip` to drop the entity's model, layers and shadow for the frame,
    /// or `EntityRenderAction::Render` to force it to draw even when vanilla's distance,
    /// view-frustum, occlusion or invisibility culling would hide it. `Default` keeps
    /// vanilla's decision. The local player's own body is not filtered.
    #[hook(
        side = "client",
        contract = "replace",
        out = "action",
        neoforge = "none (vanilla EntityRenderDispatcher.shouldRender)"
    )]
    fn entity_render_filter();
}
