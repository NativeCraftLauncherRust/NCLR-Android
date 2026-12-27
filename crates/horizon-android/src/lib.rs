//! Android entry point for NCLR.
//!
//! `android_main` is the NativeActivity thread entry (winit's `android-activity`
//! backend). It binds the engine to the Android event loop and then runs the
//! same engine path the iOS shell uses (`horizon_ios_run`), which drives
//! `entry::prepare_ios` -> platform installs -> `entry::start`.
//!
//! The Android main thread stack is only ~1-2 MiB. A debug build of the engine
//! needs far more (the winit `resumed` -> `Renderer::new` path alone overflows
//! it), so the engine runs on a large mmap'd stack while staying on the same
//! OS thread (android-activity requires the looper to be polled from the main
//! thread).

#![cfg(target_os = "android")]

use std::ffi::CString;
use winit::platform::android::activity::AndroidApp;

fn init_logging() {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("NCLR"),
    );
}

/// Where the prepared `horizon-prepare` resource tree lives inside the app:
/// `<internal files>/horizon/resources`. The game's writable dir is
/// `<internal files>/horizon/game` (current directory while the engine runs).
pub fn resource_dirs(home: &std::path::Path) -> (std::path::PathBuf, std::path::PathBuf) {
    (
        home.join("horizon").join("resources"),
        home.join("horizon").join("game"),
    )
}

/// Defaults for engine environment variables on Android, applied before an
/// optional override file is read. `HORIZON_MESH_TUNE=default` skips the
/// one-time on-device mesh-shader calibration benchmark at renderer startup:
/// on the Adreno 512 (Redmi Note 7 / sdm660) its first draws crashed inside
/// the vendor Vulkan driver (`vulkan.sdm660.so`, `vkCmdDrawIndexed`).
fn apply_android_env_defaults() {
    for (key, value) in [("HORIZON_MESH_TUNE", "default")] {
        if std::env::var_os(key).is_none() {
            // SAFETY: called at the start of `android_main`, before the engine
            // spawns any thread.
            unsafe { std::env::set_var(key, value) };
        }
    }
    // The engine runs on a 128 MiB mmap'd stack; ART still believes this thread
    // has its original ~2 MiB stack, so any JNI call from it aborts with
    // `StackOverflowError: stack size 2047KB`. Opening the audio output goes
    // through cpal's AAudio/Java interface and hit exactly that, so audio stays
    // off until the engine runs on a thread ART knows about. `HORIZON_AUDIO=1`
    // in `horizon-android.env` opts back in for testing.
    if std::env::var_os("HORIZON_NO_AUDIO").is_none() && std::env::var_os("HORIZON_AUDIO").is_none() {
        // SAFETY: as above.
        unsafe { std::env::set_var("HORIZON_NO_AUDIO", "1") };
    }
}

/// Reads `KEY=VALUE` lines from `horizon-android.env` and sets them as engine
/// environment variables. Looked up in the app's internal files dir, then its
/// external files dir, then the shared `/sdcard/Android/data/<pkg>/files` path
/// (pushable with plain adb), so flags can be switched without a rebuild.
/// Recognised keys include `HORIZON_GRAPHICS_API` (auto/vulkan/opengl) and
/// `HORIZON_MESH_TUNE` (auto/default/rebench).
fn load_env_override(home: &std::path::Path, app: &AndroidApp) {
    let mut candidates = vec![home.join("horizon-android.env")];
    if let Some(external) = app.external_data_path() {
        candidates.push(external.join("horizon-android.env"));
    }
    candidates.push(std::path::PathBuf::from(
        "/sdcard/Android/data/top.nclauncher.android/files/horizon-android.env",
    ));
    let Some(path) = candidates.iter().find(|p| p.is_file()) else {
        log::info!("NCLR: no horizon-android.env override found");
        return;
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        log::warn!("NCLR: cannot read {}", path.display());
        return;
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if key.is_empty() {
            continue;
        }
        // SAFETY: called at the start of `android_main`, before the engine
        // spawns any thread.
        unsafe { std::env::set_var(key, value) };
        log::info!("NCLR: env {key}={value} (from {})", path.display());
    }
}

/// Marker the engine's resource loader checks for (`loading_screen::missing_resources`).
fn has_prepared_resources(dir: &std::path::Path) -> bool {
    dir.join("horizon-resources.json").is_file()
}

/// Copies the prepared resource tree out of the APK's `assets/` into `dest`.
///
/// The APK carries `assets/horizon-resources.index` (one relative path per
/// line) and each file under `assets/horizon-resources/<relative path>`.
/// Files already present in `dest` are skipped, so an interrupted first run
/// continues where it stopped.
fn extract_resources_from_assets(
    app: &AndroidApp,
    dest: &std::path::Path,
) -> Result<usize, String> {
    use std::io::Read;
    let manager = app.asset_manager();
    let index_name = CString::new("horizon-resources.index").map_err(|e| e.to_string())?;
    let Some(mut index_asset) = manager.open(&index_name) else {
        return Err("horizon-resources.index is not in the APK assets".to_owned());
    };
    let mut index_text = String::new();
    index_asset
        .read_to_string(&mut index_text)
        .map_err(|e| format!("cannot read the resource index: {e}"))?;
    std::fs::create_dir_all(dest).map_err(|e| format!("cannot create {}: {e}", dest.display()))?;
    let total = index_text.lines().filter(|l| !l.trim().is_empty()).count();
    log::info!("NCLR: extracting {total} resource files from the APK to {}", dest.display());
    let mut written = 0usize;
    let mut skipped = 0usize;
    for rel in index_text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if rel.contains("..") || rel.starts_with('/') {
            return Err(format!("unsafe resource path in index: {rel}"));
        }
        let out_path = dest.join(rel);
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        if out_path.is_file() {
            skipped += 1;
            continue;
        }
        let asset_name = CString::new(format!("horizon-resources/{rel}"))
            .map_err(|e| format!("bad asset name {rel}: {e}"))?;
        let Some(mut asset) = manager.open(&asset_name) else {
            return Err(format!("APK asset missing: horizon-resources/{rel}"));
        };
        let mut buf = Vec::new();
        asset
            .read_to_end(&mut buf)
            .map_err(|e| format!("cannot read asset horizon-resources/{rel}: {e}"))?;
        let mut tmp_name = out_path.clone().into_os_string();
        tmp_name.push(".hpart");
        let tmp_path = std::path::PathBuf::from(tmp_name);
        std::fs::write(&tmp_path, &buf)
            .map_err(|e| format!("cannot write {}: {e}", tmp_path.display()))?;
        std::fs::rename(&tmp_path, &out_path)
            .map_err(|e| format!("cannot place {}: {e}", out_path.display()))?;
        written += 1;
        if written % 2000 == 0 {
            log::info!("NCLR: extracted {written} of {total} resource files");
        }
    }
    log::info!("NCLR: resources extracted: {written} written, {skipped} already there");
    Ok(written)
}

/// Picks the resource directory: the internal copy if prepared, else an
/// `adb push`-able external copy (for testing without an APK rebuild), else
/// extracts the copy bundled in the APK assets, else the (empty) internal dir
/// so the engine shows its missing-resources screen.
fn resolve_resources(app: &AndroidApp, home: &std::path::Path, internal: &std::path::Path) -> std::path::PathBuf {
    if has_prepared_resources(internal) {
        log::info!("NCLR: using internal resources at {}", internal.display());
        return internal.to_path_buf();
    }
    let mut external = Vec::new();
    if let Some(dir) = app.external_data_path() {
        external.push(dir.join("horizon").join("resources"));
    }
    external.push(std::path::PathBuf::from(
        "/sdcard/Android/data/top.nclauncher.android/files/horizon/resources",
    ));
    for dir in &external {
        if has_prepared_resources(dir) {
            log::info!("NCLR: using external resources at {}", dir.display());
            return dir.clone();
        }
    }
    match extract_resources_from_assets(app, internal) {
        Ok(_) if has_prepared_resources(internal) => {
            log::info!("NCLR: using resources extracted from the APK at {}", internal.display());
        }
        Ok(_) => log::warn!("NCLR: asset extraction finished but horizon-resources.json is still missing"),
        Err(error) => log::warn!("NCLR: no bundled resources to extract ({error})"),
    }
    let _ = home;
    internal.to_path_buf()
}

#[unsafe(no_mangle)]
pub fn android_main(app: AndroidApp) {
    init_logging();
    log::info!("NCLR: android_main entered");
    horizon_client::android_entry::set_android_app(app.clone());

    let Some(home) = app.internal_data_path() else {
        log::error!("NCLR: Android supplied no application data directory");
        return;
    };
    let (internal_resources, game_dir) = resource_dirs(&home);
    for dir in [&internal_resources, &game_dir] {
        if let Err(error) = std::fs::create_dir_all(dir) {
            log::error!("NCLR: cannot create {}: {error}", dir.display());
            return;
        }
    }
    apply_android_env_defaults();
    load_env_override(&home, &app);
    let resources = resolve_resources(&app, &home, &internal_resources);
    let resources_c = match CString::new(resources.to_string_lossy().as_bytes()) {
        Ok(value) => value,
        Err(_) => return,
    };
    let game_c = match CString::new(game_dir.to_string_lossy().as_bytes()) {
        Ok(value) => value,
        Err(_) => return,
    };
    let started = std::time::Instant::now();
    let code = match horizon_guest_stack::run_android_main(move || {
        horizon_ios::horizon_ios_run(resources_c.as_ptr(), game_c.as_ptr())
    }) {
        Ok(code) => code,
        Err(error) => {
            log::error!("NCLR: could not map the engine's guest stack: {error}");
            1
        }
    };
    log::info!(
        "NCLR: engine returned {code} after {} ms",
        started.elapsed().as_millis()
    );
    std::process::exit(if code == 0 { 0 } else { 1 });
}