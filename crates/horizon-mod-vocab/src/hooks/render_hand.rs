//! The `render_hand` hook: declarations the mod API generator reads (see `hooks/mod.rs`).
// catalog-order: 0098

pub trait Hooks {
    /// Before one first-person hand of this window's player is drawn
    /// (`RenderHandEvent`, client): a hand that holds an item or a map, the
    /// empty main hand's arm, and the empty off hand, where vanilla draws
    /// nothing. Adjust `render`'s pose, draw in the hand with `draw`, or
    /// cancel the default geometry; what the mods drew stays. Equip progress
    /// includes the item's swap scale. `draw`'s pose stack starts in the
    /// hands' view space, in blocks, +x right, +y up, -z into the screen,
    /// under the hand sway and before vanilla's per-item transforms; both
    /// hands share it, and `render.hand` says which one is asked. It is lit
    /// with the light at the eyes; add geometry with `native_draw_cube`,
    /// `native_draw_quad`, `native_draw_block` and `native_draw_item`. It
    /// joins the hand's own vertices, ahead of vanilla's: the hand's field of
    /// view, the view bob, a shader pack's hand pass and `hand_drawn`
    /// see it as they see vanilla's hand. Unlike NeoForge, the pose stack is
    /// `draw`'s own: turning it moves what you draw, `render`'s pose moves
    /// the default geometry.
    ///
    /// Version 2 adds the parts and the player's frame: `render.arm` moves the
    /// empty hand's arm and `render.item` the held item (or a map's arms and
    /// map) after the whole-hand pose, each around its own vanilla pose. Read
    /// the frame from `render`: `camera_yaw`, `move_input` (forward and left,
    /// -1..1), `velocity` in blocks per tick, `on_ground`, `sprinting`,
    /// `sneaking`, whether this hand's stack is `using_item`, how many
    /// `ticks_using_item` it has been in use, and how far the local player has
    /// mined (`mining_progress`, 0 to 1). Setting none of them draws the hand as
    /// vanilla does.
    ///
    /// A hand that holds an item draws only the item by default. Inside this
    /// callback call `event.draw.draw_local_player_arm(side, transform)` to
    /// also ask for the local player's physical left or right arm, with the
    /// current skin, arm width, cuff, swing/equip pose and light. `transform`
    /// is around the arm's vanilla pose in `draw`'s hand view space (after
    /// sway, before this event's whole-hand pose and `render.arm`/`render.item`).
    /// It returns whether the request was accepted; a non-finite transform,
    /// `scale <= 0`, a duplicate side, a map, invisibility or hidden hands are
    /// refused. A requested arm also fires `render_arm`.
    #[hook(
        side = "client",
        version = 2,
        contract = "cancel",
        out = "canceled",
        neoforge = "RenderHandEvent",
        cancellable = true
    )]
    fn render_hand();
}
