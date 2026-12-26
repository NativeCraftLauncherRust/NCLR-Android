//! Native file picker requests from client mods (`ClientHost::pick_data_files`).
use crate::game::Game;
use mod_api::DataFileImport;

impl Game<'_> {
    pub(super) fn native_glass_frame(&self, mod_id: &str, frame: &str) -> bool {
        if mod_api::content::crash::current_native_mod() != Some(mod_id)
            || self.mod_screen() != Some(mod_id) || frame.len() > 16384 || frame.is_empty() {
            return false;
        }
        #[cfg(target_os = "ios")]
        {
            crate::entry::ios_launcher::NATIVE_UI
                .get()
                .is_some_and(|ui| (ui.glass_frame)(frame))
        }
        #[cfg(not(target_os = "ios"))]
        {
            false
        }
    }

    pub(super) fn present_mod_panel(&self, mod_id: &str, frame: &str) -> i32 {
        let Some(owner) = mod_api::content::crash::current_native_mod() else {
            return 0;
        };
        if owner != mod_id
            || !mod_api::__private::mod_index(owner).is_some_and(mod_api::__private::mod_index_on)
            || self.mod_screen() != Some(owner)
            || frame.len() > 16384
            || frame.is_empty()
        {
            return 0;
        }
        #[cfg(target_os = "ios")]
        {
            crate::entry::ios_launcher::NATIVE_UI
                .get()
                .map_or(0, |ui| (ui.mod_panel)(mod_id, frame))
        }
        #[cfg(not(target_os = "ios"))]
        {
            0
        }
    }

    /// Asks the platform's file picker for files ending in `extensions` and copies the chosen
    /// ones into mod `mod_id`'s `data_files()` root. See
    /// [`mod_api::ClientHost::pick_data_files`].
    pub(super) fn pick_data_files(&self, mod_id: &str, extensions: &[String]) -> bool {
        Game::is_loaded(mod_id) && crate::data_import::pick(mod_id, extensions)
    }
    /// Mod `mod_id`'s latest [`Self::pick_data_files`] outcome. See
    /// [`mod_api::ClientHost::data_file_import`].
    pub(super) fn data_file_import(&self, mod_id: &str) -> DataFileImport {
        crate::data_import::take(mod_id)
    }
}
