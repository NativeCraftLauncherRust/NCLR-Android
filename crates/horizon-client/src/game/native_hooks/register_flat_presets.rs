use super::*;

impl Game<'_> {
    /// Collect flat-level preset registrations once at client startup.
    pub(in crate::game) fn native_register_flat_presets(
        context: &mod_api::RegistrationContext,
        presets: &mut Vec<mod_api::FlatWorldPreset>,
    ) {
        Self::fire_register_flat_presets(context, presets);
    }
}
