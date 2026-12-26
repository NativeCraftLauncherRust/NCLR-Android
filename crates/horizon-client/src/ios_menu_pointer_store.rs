//! Where the menu pointer's L/R pair was left, beside the game's other files.
//!
//! The file is JSON: `{"x": 0.86, "y": 0.42}` as fractions of the screen. Other keys are
//! kept, since a launcher or an older build may have written them. A write goes to a
//! temporary file that is renamed over the old one, so a failed or interrupted write
//! cannot leave half a file behind.
use std::path::{Path, PathBuf};

/// `HORIZON_HOME` holds the file; a game without one has nowhere to keep it.
fn home() -> Option<PathBuf> {
    std::env::var_os("HORIZON_HOME").map(PathBuf::from)
}

fn path_in(home: &Path) -> PathBuf {
    home.join("ios-menu-pointer.json")
}

/// The place the pair was left, if the file holds one.
pub fn load() -> Option<[f32; 2]> {
    let home = home()?;
    load_at(&path_in(&home))
}

/// Saves the place the pair was left, keeping everything else the file holds.
pub fn save(offset: [f32; 2]) {
    let Some(home) = home() else {
        log::warn!("Horizon: no HORIZON_HOME, so the menu pointer's place is not saved");
        return;
    };
    save_at(&path_in(&home), offset);
}

pub(crate) fn load_at(path: &Path) -> Option<[f32; 2]> {
    let bytes = std::fs::read(path).ok()?;
    let json: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    Some([
        json.get("x")?.as_f64()? as f32,
        json.get("y")?.as_f64()? as f32,
    ])
}

pub(crate) fn save_at(path: &Path, offset: [f32; 2]) {
    let mut json: serde_json::Value = std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    if !json.is_object() {
        json = serde_json::json!({});
    }
    if let Some(map) = json.as_object_mut() {
        map.insert("x".to_owned(), serde_json::json!(offset[0]));
        map.insert("y".to_owned(), serde_json::json!(offset[1]));
    }
    let Ok(text) = serde_json::to_string_pretty(&json) else {
        log::warn!("Horizon: the menu pointer's place could not be encoded");
        return;
    };
    // A fixed temporary name is enough: only the game's main thread writes this file.
    let temporary = path.with_extension("json.tmp");
    if let Err(error) = std::fs::write(&temporary, text) {
        log::warn!(
            "Horizon: the menu pointer's place was not written ({}): {error}",
            temporary.display()
        );
        return;
    }
    if let Err(error) = std::fs::rename(&temporary, path) {
        log::warn!(
            "Horizon: the menu pointer's place was not replaced ({}): {error}",
            path.display()
        );
        let _ = std::fs::remove_file(&temporary);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writable on hosts whose temporary folder the sandbox refuses; set by the test run.
    fn scratch(name: &str) -> PathBuf {
        let root = std::env::var_os("NCLR_TEST_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let directory = root.join(format!("nclr-menu-pointer-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).expect("a test directory");
        directory
    }

    #[test]
    fn a_saved_place_round_trips() {
        let directory = scratch("round-trip");
        let path = directory.join("ios-menu-pointer.json");
        save_at(&path, [0.25, 0.75]);
        assert_eq!(load_at(&path), Some([0.25, 0.75]));
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn saving_keeps_the_other_keys_and_leaves_no_temporary_file() {
        let directory = scratch("merge");
        let path = directory.join("ios-menu-pointer.json");
        std::fs::write(
            &path,
            r#"{"x": 0.1, "y": 0.2, "note": "kept", "version": 1}"#,
        )
        .unwrap();
        save_at(&path, [0.3, 0.4]);
        let json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        // Written from `f32`, so the file holds the nearest double to it.
        let near = |value: Option<f64>, want: f32| {
            (value.expect("a number") - f64::from(want)).abs() < 1e-6
        };
        assert!(near(json["x"].as_f64(), 0.3));
        assert!(near(json["y"].as_f64(), 0.4));
        assert_eq!(json["note"].as_str(), Some("kept"));
        assert_eq!(json["version"].as_u64(), Some(1));
        assert!(!path.with_extension("json.tmp").exists());
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn a_missing_or_broken_file_saves_a_fresh_one() {
        let directory = scratch("fresh");
        let path = directory.join("ios-menu-pointer.json");
        assert_eq!(load_at(&path), None);
        save_at(&path, [0.6, 0.7]);
        assert_eq!(load_at(&path), Some([0.6, 0.7]));
        std::fs::write(&path, b"not json").unwrap();
        assert_eq!(load_at(&path), None);
        save_at(&path, [0.8, 0.9]);
        assert_eq!(load_at(&path), Some([0.8, 0.9]));
        let _ = std::fs::remove_dir_all(directory);
    }
}
