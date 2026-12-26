//! Native file picker bridge for client mods (`ClientHost::pick_data_files`).
//!
//! A platform installs its picker with [`set_picker`]. The game's host call
//! [`Game::pick_data_files`](crate::game::Game::pick_data_files) forwards to it, and the
//! platform copies the chosen files into the mod's `data_files()` root, then reports the
//! result with [`complete`]. The game keeps one request per mod and answers
//! [`take`] with its state.
use mod_api::DataFileImport;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// Shows the platform's native file picker for files whose names end in one of `extensions`
/// (lowercase ASCII letters and digits, without the dot) and copies the chosen files into
/// `destination`, an existing absolute directory, replacing files of the same name. `request`
/// identifies the import; call [`complete`] with how many files were copied (`0` when the
/// player cancelled, a negative number when the picker could not be shown).
pub type Picker = fn(request: u64, destination: &str, extensions: &[String]);

struct Imports {
    picker: Option<Picker>,
    next_request: u64,
    /// The mod id each open request belongs to.
    requests: HashMap<u64, String>,
    /// Each mod's latest request and its state.
    mods: HashMap<String, (u64, DataFileImport)>,
}

static IMPORTS: LazyLock<Mutex<Imports>> = LazyLock::new(|| {
    Mutex::new(Imports {
        picker: None,
        next_request: 1,
        requests: HashMap::new(),
        mods: HashMap::new(),
    })
});

/// Installs the platform's file picker, replacing any earlier one. `None` removes it, so
/// [`pick`] answers false again.
pub fn set_picker(picker: Option<Picker>) {
    IMPORTS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .picker = picker;
}

/// Whether `mod_id` names a mod this game loaded and has no path separators.
fn valid_mod_id(mod_id: &str) -> bool {
    !mod_id.is_empty()
        && mod_id.len() <= 64
        && !mod_id.contains(['/', '\\'])
        && mod_id != "."
        && mod_id != ".."
}

/// Whether `extensions` is a non-empty list of at most 8 alphanumeric extensions of 1 to 16
/// bytes.
fn valid_extensions(extensions: &[String]) -> bool {
    !extensions.is_empty()
        && extensions.len() <= 8
        && extensions.iter().all(|extension| {
            (1..=16).contains(&extension.len())
                && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
        })
}

/// Starts a picker request for mod `mod_id`. The destination is the mod's `data_files()` root,
/// `<game folder>/horizon-mod-data/<mod_id>`, created when missing. Returns false, with
/// nothing shown, for an invalid id or extension list, when no picker is installed, when a
/// picker is already open for this mod, or when the destination cannot be made.
pub fn pick(mod_id: &str, extensions: &[String]) -> bool {
    if !valid_mod_id(mod_id) || !valid_extensions(extensions) {
        return false;
    }
    let (request, picker, destination) = {
        let mut imports = IMPORTS.lock().unwrap_or_else(|error| error.into_inner());
        let Some(picker) = imports.picker else {
            return false;
        };
        if imports
            .mods
            .get(mod_id)
            .is_some_and(|(_, state)| *state == DataFileImport::Picking)
        {
            return false;
        }
        let destination = std::env::current_dir()
            .unwrap_or_default()
            .join("horizon-mod-data")
            .join(mod_id);
        if let Err(error) = std::fs::create_dir_all(&destination) {
            log::warn!("horizon: cannot make data folder for {mod_id}: {error}");
            return false;
        }
        let request = imports.next_request;
        imports.next_request += 1;
        // A mod has one request at a time: drop its earlier one.
        if let Some((old, _)) = imports.mods.insert(
            mod_id.to_owned(),
            (request, DataFileImport::Picking),
        ) {
            imports.requests.remove(&old);
        }
        imports.requests.insert(request, mod_id.to_owned());
        (request, picker, destination.to_string_lossy().into_owned())
    };
    // The picker may report a failure through `complete` before returning, so call it
    // without the lock held.
    picker(request, &destination, extensions);
    true
}

/// Records the outcome of request `request`: `copied` files were copied, `0` when the player
/// cancelled, or a negative number when the picker could not be shown. Unknown requests are
/// ignored.
pub fn complete(request: u64, copied: i32) {
    let mut imports = IMPORTS.lock().unwrap_or_else(|error| error.into_inner());
    let Some(mod_id) = imports.requests.remove(&request) else {
        return;
    };
    let outcome = if copied < 0 {
        DataFileImport::Unavailable
    } else {
        DataFileImport::Done {
            copied: copied as u32,
        }
    };
    if let Some((current, state)) = imports.mods.get_mut(&mod_id) {
        if *current == request {
            *state = outcome;
        }
    }
}

/// Mod `mod_id`'s latest request state. Reading `Done` or `Unavailable` clears it back to
/// `Idle`; `Picking` stays until the platform reports the outcome.
pub fn take(mod_id: &str) -> DataFileImport {
    let mut imports = IMPORTS.lock().unwrap_or_else(|error| error.into_inner());
    let Some((_, state)) = imports.mods.get_mut(mod_id) else {
        return DataFileImport::Idle;
    };
    let outcome = *state;
    if outcome != DataFileImport::Picking {
        *state = DataFileImport::Idle;
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    static SEEN: StdMutex<Vec<(u64, String, Vec<String>)>> = StdMutex::new(Vec::new());

    fn record(request: u64, destination: &str, extensions: &[String]) {
        SEEN.lock()
            .unwrap()
            .push((request, destination.to_owned(), extensions.to_vec()));
    }

    #[test]
    fn a_request_runs_through_picking_to_done_and_clears_on_read() {
        set_picker(None);
        assert!(!pick("ysm", &["ysm".into()]), "no picker, nothing shown");
        assert_eq!(take("ysm"), DataFileImport::Idle);

        set_picker(Some(record));
        assert!(!pick("ysm", &[]), "no extension");
        assert!(!pick("ysm", &[".".into()]), "a dot is not an extension");
        assert!(!pick("ysm", &["y/sm".into()]), "a separator is refused");
        assert!(!pick("../other", &["ysm".into()]), "an id with a path is refused");

        assert!(pick("ysm", &["ysm".into(), "zip".into()]));
        let seen = SEEN.lock().unwrap().clone();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].2, ["ysm", "zip"]);
        assert!(
            std::path::Path::new(&seen[0].1).ends_with("horizon-mod-data/ysm"),
            "destination is the mod's data root: {}",
            seen[0].1
        );
        assert!(std::path::Path::new(&seen[0].1).is_dir());
        assert_eq!(take("ysm"), DataFileImport::Picking);
        assert_eq!(take("ysm"), DataFileImport::Picking, "picking is not consumed");
        assert!(!pick("ysm", &["ysm".into()]), "a second picker while one is open");

        complete(seen[0].0, 2);
        assert_eq!(take("ysm"), DataFileImport::Done { copied: 2 });
        assert_eq!(take("ysm"), DataFileImport::Idle, "done is read once");

        assert!(pick("ysm", &["ysm".into()]));
        let second = SEEN.lock().unwrap()[1].0;
        complete(second, -1);
        assert_eq!(take("ysm"), DataFileImport::Unavailable);
        assert_eq!(take("ysm"), DataFileImport::Idle);
        complete(9999, 1);
        set_picker(None);
        let _ = std::fs::remove_dir_all("horizon-mod-data");
    }
}
