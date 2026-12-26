//! A ghost projection of vanilla blocks in the world (issue #41): read the loaded
//! blocks around the camera and draw a stone shell as world model instances.
//!
//! The mod's `Hooks` impl passes its hooks here:
//!
//! ```rust,ignore
//! fn model_baking_completed(&self, host: &mut dyn ClientHost, event: &mut ModelBakingCompletedEvent) {
//!     self.projection.model_baking_completed(host, event);
//! }
//!
//! fn submit_custom_geometry(&self, host: &dyn ClientHost, event: &mut SubmitCustomGeometryEvent<'_>) {
//!     self.projection.submit_custom_geometry(host, event);
//! }
//! ```
// ANCHOR: projection
use mod_api::{
    BlockState, ClientHost, Identifier, ModelBakingCompletedEvent, ModelInstance, ModelRef,
    SubmitCustomGeometryEvent,
};
use std::cell::{Cell, RefCell};

const STONE_MODEL: &str = "minecraft:block/stone";

/// What to draw where a nearby block is air: `minecraft:block/stone`.
#[derive(Default)]
pub struct Projection {
    model: RefCell<Option<ModelRef>>,
    air: Cell<Option<BlockState>>,
}

impl Projection {
    /// Models are rebaked on every resource reload: resolve the stone model again
    /// (or through `block_models(stone)` when the state is not known by name).
    pub fn model_baking_completed(
        &self,
        host: &mut dyn ClientHost,
        _event: &mut ModelBakingCompletedEvent,
    ) {
        let id = Identifier::parse(STONE_MODEL).expect("minecraft:block/stone is an identifier");
        *self.model.borrow_mut() = host.render_assets().model(&id).ok();
        self.air.set(host.block_state_id("minecraft:air"));
    }

    /// A 3x3x3 ghost shell centred on the camera's block: draw stone wherever the
    /// client's own chunk says the block is air.
    pub fn submit_custom_geometry(
        &self,
        host: &dyn ClientHost,
        event: &mut SubmitCustomGeometryEvent<'_>,
    ) {
        // A spent budget only loses this frame; leave the rest of the work to the
        // next one instead of running into the epoch deadline.
        if host.hook_budget_remaining().is_some_and(|left| left < 5) {
            return;
        }
        let Some(model) = *self.model.borrow() else {
            return;
        };
        let [x, y, z] = event.view.camera;
        let (cx, cy, cz) = (x.floor() as i32, y.floor() as i32, z.floor() as i32);
        let mut positions = Vec::with_capacity(27);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    positions.push([cx + dx, cy + dy, cz + dz]);
                }
            }
        }
        // One read for the whole shell; `None` there means this client does not
        // hold the chunk, and those positions stay undrawn.
        let Some(states) = host.client_block_states(&positions) else {
            return;
        };
        let air = self.air.get();
        let instances: Vec<_> = positions
            .iter()
            .zip(states)
            .filter(|(_, id)| id.and_then(|id| host.block_state_from_id(id)) == air)
            .map(|(position, _)| {
                let [x, y, z] = *position;
                ModelInstance::at([f64::from(x), f64::from(y), f64::from(z)], 0xFFFF_FFFF)
            })
            .collect();
        if !instances.is_empty() {
            let _ = event.draw.draw_model_instances(model, &instances);
        }
    }
}
// ANCHOR_END: projection
