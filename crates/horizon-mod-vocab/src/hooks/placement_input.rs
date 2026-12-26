//! Local BlockItem input, before prediction and the existing click event.
pub trait Hooks {
    /// Original click and editable hit on the targeted block. Set cancel to stop
    /// both hands before prediction. A finite [yaw, pitch] in degrees affects
    /// only integrated placement. Remote servers always use real rotation.
    #[hook(side = "client", contract = "cancel", out = "cancel", cancellable = true)]
    fn placement_input(
        click: &BlockClick<'_>,
        hit: &mut BlockHit,
        rotation: &mut Option<[f32; 2]>,
        cancel: &mut bool,
    );
}
