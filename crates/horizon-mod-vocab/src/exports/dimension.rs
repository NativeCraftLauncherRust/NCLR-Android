pub use world::dimension::{
    BiomePoint, BiomeSourceKind, DimensionSettings, DimensionSettingsV1, FLAT_GENERATOR, FlatGenerator, FlatLayer, FlatWorldPreset,
    LevelDimensionType, LevelDimensionTypeV1,
};
mod __private {
    /// The levels the mods registered, for the executable to hand to the
    /// engine before any world opens.
    pub use crate::world::dimension::dimension_declarations;
}
