
//! Custom flat-level preset registration.

pub trait Hooks {
    /// Register flat-level presets once at client startup. Each valid preset
    /// (`example:my_flat`, id namespaced outside `minecraft`, layers within the
    /// flat bounds) is appended to the Create Flat World preset list in
    /// registration order; an id already in the list is refused.
    ///
    /// ```rust,ignore
    /// fn register_flat_presets(
    ///     &self,
    ///     _: &RegistrationContext,
    ///     event: &mut RegisterFlatPresetsEvent<'_>,
    /// ) {
    ///     event.presets.push(FlatWorldPreset {
    ///         id: "example:stone_flat".into(),
    ///         display: "minecraft:stone".into(),
    ///         biome: "minecraft:plains".into(),
    ///         features: false,
    ///         lakes: false,
    ///         layers: vec![FlatLayer::new("minecraft:stone", 4)],
    ///         structure_sets: Vec::new(),
    ///     });
    /// }
    /// ```
    #[hook(
        side = "client",
        contract = "collect",
        out = "presets",
        context = "registration"
    )]
    fn register_flat_presets();
}
