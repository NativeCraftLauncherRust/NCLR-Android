//! Local BlockItem target, after `placement_input`: editable clicked block and hit.
pub trait Hooks {
    /// Original click plus editable target block, hit and placement context.
    /// `target` starts at `click.pos`. Change it together with `hit` to place
    /// against another loaded block in reach. Invalid targets or hits fall back
    /// to the original click. A finite [yaw, pitch] in degrees affects only the
    /// integrated server owner; remote servers always use real rotation.
    #[hook(side = "client", contract = "cancel", out = "cancel", cancellable = true)]
    fn placement_target_input(
        click: &BlockClick<'_>,
        target: &mut BlockPos,
        hit: &mut BlockHit,
        rotation: &mut Option<[f32; 2]>,
        cancel: &mut bool,
    );
}