//! Native file picker requests from client mods.

/// What a mod's latest [`ClientHost::pick_data_files`](crate::ClientHost::pick_data_files)
/// request is doing, as
/// [`ClientHost::data_file_import`](crate::ClientHost::data_file_import) reports it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, horizon_mod_api_macros::Wire)]
#[non_exhaustive]
pub enum DataFileImport {
    /// No request is open, and none finished since the last read.
    #[default]
    Idle,
    /// The platform's file picker is open; the player has not finished choosing.
    Picking,
    /// The picker closed and `copied` files were copied into the mod's `data_files()` root
    /// (`0` when the player cancelled).
    Done {
        /// How many files were copied.
        copied: u32,
    },
    /// The platform could not show a picker.
    Unavailable,
}
