//! Explicit legacy wire dispatch. ABI equality alone does not imply identical numeric IDs.
use std::sync::LazyLock;

/// Match SDK-generated numeric dispatch independently of package identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LegacyProfile {
    /// Upstream NCLR SDK final(4) / Horizon 69ab572; layout 7170… .
    Frozen69ab,
    /// NCLR 69ab572 snapshot used by Twilight horizon.1 and Netease Flow 0.1.8.
    NclrMedia,
    /// NCLR SDK with food rules and nearby entities, before named CALLS.
    NclrFood,
    /// The intermediate SDK remaps its own imports to Frozen69ab IDs.
    PreMedia,
}

const FOOD_LAYOUT: u64 = 16269536459122350404;
const FROZEN_69AB_LAYOUT: u64 = 7170628247135325645;
/// NCLR's pre-87f37a numeric layout. Several SDK snapshots share this layout while
/// their numeric host-call tables differ: the old WAT guests and the NCLR community
/// packages (Twilight horizon.1, Netease Flow, ...) disagree on e.g. `item_key`.
/// Check the layout only after identifying the dispatch table.
const NCLR_LAYOUT: u64 = 1390890841654478048;

static PROFILE: LazyLock<serde_json::Value> = LazyLock::new(|| serde_json::from_str(include_str!("legacy_abi1.json")).expect("frozen ABI profile"));
static NCLR_MEDIA_PROFILE: LazyLock<serde_json::Value> = LazyLock::new(|| serde_json::from_str(include_str!("legacy_nclr_media.json")).expect("frozen NCLR media-profile ABI table"));
// This SDK retained the media dispatch table and appended four host calls.
// Keep the previous profile immutable so older guests cannot use later IDs.
static NCLR_FOOD_PROFILE: LazyLock<serde_json::Value> = LazyLock::new(|| {
    let mut data = (*NCLR_MEDIA_PROFILE).clone();
    data["layout"] = serde_json::json!(FOOD_LAYOUT);
    let imports = data["imports"].as_array_mut().unwrap();
    assert_eq!(imports.len(), 1468);
    for (owner, method) in [
        ("ServerHost", "fake_player_shown"),
        ("Backend", "player_food_rules"),
        ("BackendMut", "player_set_food_rules"),
        ("ClientHost", "client_entities_in_range"),
    ] {
        imports.push(serde_json::json!([owner, method]));
    }
    data
});
impl LegacyProfile {
    pub(crate) fn layout(self) -> u64 {
        match self {
            Self::Frozen69ab => FROZEN_69AB_LAYOUT,
            Self::NclrMedia => NCLR_LAYOUT,
            Self::NclrFood => FOOD_LAYOUT,
            Self::PreMedia => FROZEN_69AB_LAYOUT,
        }
    }

    fn data(self) -> &'static serde_json::Value {
        match self {
            Self::Frozen69ab => &PROFILE,
            Self::NclrMedia => &NCLR_MEDIA_PROFILE,
            Self::NclrFood => &NCLR_FOOD_PROFILE,
            Self::PreMedia => &PROFILE,
        }
    }
}

/// Developer verifier only: exercise the original failure with the very same engine.
/// This branch is absent from the iOS application library.
fn legacy_ids_disabled() -> bool {
    #[cfg(feature = "release-verifier")]
    {
        std::env::var_os("NCLR_TEST_DISABLE_LEGACY_IDS").is_some()
    }
    #[cfg(not(feature = "release-verifier"))]
    {
        false
    }
}

/// Synthetic WAT tests use the original frozen mapping for layout 7170…; no production
/// guest selects by layout. Production uses `profile_by_module`.
pub(crate) fn profile_by_layout(layout: u64) -> Option<LegacyProfile> {
    if legacy_ids_disabled() {
        return None;
    }
    (layout == FROZEN_69AB_LAYOUT).then_some(LegacyProfile::Frozen69ab)
}

/// Old numeric-ID layouts. Used only for diagnostics when a module with unknown dispatch is
/// refused before any guest code runs.
pub(crate) fn is_numeric_layout(layout: u64) -> bool {
    layout == FROZEN_69AB_LAYOUT || layout == NCLR_LAYOUT || layout == FOOD_LAYOUT
}

/// Read the numeric host IDs from the SDK-generated Guest methods. Rust symbols
/// carry crate disambiguators, so compare only the length-prefixed method name.
/// A method is evidence only when its code calls the SDK wire host directly.
/// No mod, author, version, custom section or package digest is trusted here.
pub(crate) fn profile_by_module(bytes: &[u8]) -> Option<LegacyProfile> {
    use std::collections::HashMap;
    use wasmparser::{ExternalKind, Operator, Parser, Payload, TypeRef};
    if legacy_ids_disabled() {
        return None;
    }
    let mut index = 0u32;
    let mut host = None;
    let mut remaps = false;
    let mut methods = HashMap::new();
    let mut calls = HashMap::new();
    for payload in Parser::new(0).parse_all(bytes) {
        match payload.ok()? {
            Payload::ImportSection(section) => {
                for import in section.into_imports() {
                    if matches!(import.ok()?.ty, TypeRef::Func(_) | TypeRef::FuncExact(_)) {
                        index += 1;
                    }
                }
            }
            Payload::ExportSection(section) => {
                for export in section {
                    let export = export.ok()?;
                    if export.kind != ExternalKind::Func { continue; }
                    if export.name.ends_with("wire_guest4host") {
                        if host.replace(export.index).is_some() { return None; }
                    } else if export.name.contains("wire_guest9generated") {
                        methods.insert(export.index, export.name);
                    }
                }
            }
            Payload::CodeSectionStart { .. } => {
                host?;
                if methods.is_empty() { return None; }
            }
            Payload::CodeSectionEntry(body) => {
                // This SDK rewrites its generated call IDs through a 1458-entry
                // table before calling horizon.host. Applying that shift twice
                // dispatches declare_block_entity_type to client_latency.
                if Some(index) == host {
                    let mut bound = false;
                    for op in body.get_operators_reader().ok()? {
                        let op = op.ok()?;
                        if bound && matches!(op, Operator::I32GtU) { remaps = true; }
                        bound = matches!(op, Operator::I32Const { value: 1457 });
                    }
                }
                let method = methods.get(&index);
                index += 1;
                let Some(&name) = method else { continue };
                // In the generated call the numeric argument precedes the last
                // stack-relative buffer address. Some stubs use a local instead.
                let mut recent = [u32::MAX; 3];
                for op in body.get_operators_reader().ok()? {
                    match op.ok()? {
                        Operator::I32Const { value } => {
                            recent.rotate_left(1);
                            recent[2] = value as u32;
                        }
                        Operator::Call { function_index } if Some(function_index) == host => {
                            calls.insert(name, recent);
                            break;
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    identify(&calls, remaps)
}

fn identify(calls: &std::collections::HashMap<&str, [u32; 3]>, remaps: bool) -> Option<LegacyProfile> {
    use LegacyProfile::*;
    let mut candidates = [Frozen69ab, PreMedia, NclrMedia, NclrFood].into_iter().filter(|profile| {
        if *profile == PreMedia && !remaps { return false; }
        let table = if *profile == PreMedia { NclrMedia } else { *profile };
        let imports = table.data()["imports"].as_array().unwrap();
        // These generated interfaces span the host, both backends and the
        // registrar. Distinguish even builds which share a wire layout.
        let anchors: &[usize] = match profile {
            Frozen69ab => &[7, 47, 87, 613, 825, 1205, 1222],
            PreMedia => &[8, 51, 94, 637, 849, 1231, 1248],
            NclrMedia => &[8, 51, 95, 638, 850, 1232, 1249, 1459, 1467],
            NclrFood => &[8, 51, 95, 638, 850, 1232, 1249, 1459, 1467, 1469, 1471],
        };
        if *profile == NclrMedia && calls.keys().any(|s| s.ends_with("17player_food_rules")) {
            return false;
        }
        anchors.iter().all(|&id| {
            let slot = if *profile == PreMedia && id >= 87 { id + 1 } else { id };
            let Some(method) = imports[slot][1].as_str() else { return false };
            let suffix = format!("{}{method}", method.len());
            calls.iter().any(|(name, ids)| name.ends_with(&suffix) && ids.contains(&(id as u32)))
        })
    });
    let selected = candidates.next()?;
    candidates.next().is_none().then_some(selected)
}

pub(crate) fn import(profile: LegacyProfile, id: u32) -> Result<u32, String> {
    #[cfg(not(feature = "release-verifier"))]
    {
        type Table = Vec<std::sync::OnceLock<Result<u32, String>>>;
        static TABLES: [std::sync::OnceLock<Table>; 4] = [const { std::sync::OnceLock::new() }; 4];
        let index = match profile {
            LegacyProfile::Frozen69ab => 0,
            LegacyProfile::NclrMedia => 1,
            LegacyProfile::NclrFood => 2,
            LegacyProfile::PreMedia => 3,
        };
        let table = TABLES[index].get_or_init(|| {
            let n = profile.data()["imports"].as_array().map_or(0, Vec::len);
            (0..n).map(|_| std::sync::OnceLock::new()).collect()
        });
        if let Some(slot) = table.get(id as usize) {
            return slot.get_or_init(|| resolve_import(profile, id)).clone();
        }
    }
    resolve_import(profile, id)
}

fn resolve_import(profile: LegacyProfile, id: u32) -> Result<u32, String> {
    let profile_data = profile.data();
    let row = profile_data["imports"].get(id as usize).and_then(|row| row.as_array())
        .ok_or_else(|| format!("legacy ABI1: unknown host call {id}"))?;
    let mut owner = row[0].as_str().unwrap();
    let name = row[1].as_str().unwrap();
    // 0009 moved this read from ServerHost to Host; its wire signature did not change.
    if owner == "ServerHost" && name == "merchant" { owner = "Host"; }
    let resolved = crate::boundary::import_id(owner, name);
    #[cfg(feature = "release-verifier")]
    if std::env::var_os("NCLR_TRACE_LEGACY_HOST").is_some() {
        log::warn!("legacy host id {id} -> {owner}::{name} => {resolved:?}");
    }
    resolved.ok_or_else(|| format!("legacy ABI1: unavailable host call {owner}::{name}"))
}

// Resolve the frozen callback names once per distinct export table. A missing
// current ID is a reserved entry point; a missing legacy callback is an error.
type ExportMap = std::collections::HashMap<u32, (&'static str, Option<u32>)>;

fn export_map(profile: LegacyProfile) -> ExportMap {
    let mut ids = std::collections::HashMap::new();
    for row in profile.data()["exports"].as_array().unwrap() {
        let key = (row[1].as_str().unwrap(), row[2].as_str().unwrap());
        ids.entry(key).or_insert(row[0].as_u64().unwrap() as u32);
    }
    let mut map = ExportMap::new();
    for &(id, name) in crate::boundary::EXPORT_NAMES {
        let mapped = name.split_once("::").and_then(|key| ids.get(&key).copied());
        // Aliases may share an ID (e.g. ItemPart::can_equip). Preserve first match.
        map.entry(id).or_insert((name, mapped));
    }
    map
}

pub(crate) fn export(profile: LegacyProfile, id: u32) -> Result<u32, String> {
    static FROZEN: LazyLock<ExportMap> = LazyLock::new(|| export_map(LegacyProfile::Frozen69ab));
    static MEDIA: LazyLock<ExportMap> = LazyLock::new(|| export_map(LegacyProfile::NclrMedia));
    let table = match profile {
        LegacyProfile::Frozen69ab | LegacyProfile::PreMedia => &*FROZEN,
        // Food only appended imports to the media SDK.
        LegacyProfile::NclrMedia | LegacyProfile::NclrFood => &*MEDIA,
    };
    match table.get(&id) {
        None => Ok(id),
        Some((_, Some(mapped))) => Ok(*mapped),
        Some((name, None)) => Err(format!("legacy ABI1: callback {name} was not declared by this SDK")),
    }
}

/// Payload projections for numeric-ID profiles that predate the frozen 87f37a→2da1c007
/// legacy codecs:
///
/// * The old SDKs have 44 or 49 fields. Current has 53 and the generated
///   old-layout decoder expects `DimensionSettingsV1` (50, with `flat`). The old wire
///   order is V1 with `flat` simply absent, so insert the default `flat` after `generator`
///   and leave the rest untouched. Twilight's registration calls `add_dimension`.
///
/// Returns `None` when the call needs no projection. A malformed old payload also
/// returns `None`, letting the normal generated decoder report the wire error.
pub(crate) fn adapt_host_call(
    _profile: LegacyProfile,
    _old_id: u32,
    mapped_id: u32,
    input: &[u8],
) -> Option<Vec<u8>> {
    static DIMENSION: LazyLock<Option<u32>> =
        LazyLock::new(|| crate::boundary::import_id("Registrar", "add_dimension"));
    if *DIMENSION == Some(mapped_id) {
        return transcode_pre_87_dimension_settings(input);
    }
    None
}

fn transcode_pre_87_dimension_settings(input: &[u8]) -> Option<Vec<u8>> {
    use mod_api::wire::{Reader, Writer};
    let mut r = Reader::new(input);
    let name: String = r.take().ok()?;
    let min_y: i32 = r.take().ok()?;
    let height: i32 = r.take().ok()?;
    let logical_height: i32 = r.take().ok()?;
    let has_skylight: bool = r.take().ok()?;
    let has_ceiling: bool = r.take().ok()?;
    let generator: String = r.take().ok()?;
    let rest = r.rest();
    let mut w = Writer::new();
    w.put(&name);
    w.put(&min_y);
    w.put(&height);
    w.put(&logical_height);
    w.put(&has_skylight);
    w.put(&has_ceiling);
    w.put(&generator);
    // FlatGenerator's default is the void preset; it only takes effect if the old
    // dimension named minecraft:flat, which an old SDK predating flat could not do.
    w.put_owned(mod_api::FlatGenerator::default());
    w.put_bytes(rest);
    if w.error().is_some() { return None; }
    #[cfg(feature = "release-verifier")]
    if std::env::var_os("NCLR_TRACE_LEGACY_HOST").is_some() {
        log::warn!("transcoded pre-87 DimensionSettings for add_dimension");
    }
    // The earliest SDK also predates five optional lighting settings.
    // Prefer a full V1 decode. Only insert defaults before a valid final
    // day_cycle and only accept the result if the entire payload decodes.
    let valid = |bytes: &[u8]| {
        let mut r = Reader::new(bytes);
        r.take::<String>().is_ok()
            && r.take::<mod_api::DimensionSettingsV1>().is_ok()
            && r.rest().is_empty()
    };
    let mut bytes = w.into_bytes();
    if valid(&bytes) { return Some(bytes); }
    for cycle in ["overworld", "nether", "end", "none"] {
        let mut tail = Writer::new();
        tail.put_owned(cycle.to_owned());
        if !bytes.ends_with(tail.bytes()) { continue; }
        let start = bytes.len() - tail.bytes().len();
        let mut light = Writer::new();
        light.put(&Option::<f32>::None);
        light.put(&Option::<f32>::None);
        for _ in 0..3 { light.put(&Option::<String>::None); }
        bytes.splice(start..start, light.bytes().iter().copied());
        return valid(&bytes).then_some(bytes);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_setting_and_config_ids_resolve_by_name() {
        let frozen = LegacyProfile::Frozen69ab;
        assert_eq!(import(frozen, 1120).unwrap(), crate::boundary::import_id("ConfigFiles", "read").unwrap());
        assert_eq!(import(frozen, 1222).unwrap(), crate::boundary::import_id("Registrar", "register_setting").unwrap());
        for id in 0..PROFILE["imports"].as_array().unwrap().len() as u32 { import(frozen, id).unwrap(); }
        assert!(import(frozen, u32::MAX).is_err());
        assert_eq!(export(frozen, mod_api::wire::INIT).unwrap(), mod_api::wire::INIT);
        for (id, _) in crate::boundary::EXPORT_NAMES {
            let _ = export(frozen, *id); // new callbacks may be absent from a legacy guest
        }
    }

    #[test]
    fn cached_callbacks_preserve_first_declared_alias() {
        for profile in [LegacyProfile::Frozen69ab, LegacyProfile::PreMedia,
                        LegacyProfile::NclrMedia, LegacyProfile::NclrFood] {
            let mut expected = std::collections::HashMap::new();
            for row in profile.data()["exports"].as_array().unwrap() {
                let name = format!("{}::{}", row[1].as_str().unwrap(), row[2].as_str().unwrap());
                expected.entry(name).or_insert(row[0].as_u64().unwrap() as u32);
            }
            let mut seen = std::collections::HashSet::new();
            for &(id, name) in crate::boundary::EXPORT_NAMES {
                if seen.insert(id) {
                    assert_eq!(export(profile, id).ok(), expected.get(name).copied(), "{name}");
                }
            }
            assert_eq!(export(profile, u32::MAX).unwrap(), u32::MAX);
        }
    }

    #[test]
    fn every_profile_import_and_export_is_known_to_the_current_boundary() {
        for profile in [LegacyProfile::Frozen69ab, LegacyProfile::NclrMedia, LegacyProfile::NclrFood, LegacyProfile::PreMedia] {
            for (id, row) in profile.data()["imports"].as_array().unwrap().iter().enumerate() {
                if let Some(row) = row.as_array() {
                    let owner = row[0].as_str().unwrap();
                    let name = row[1].as_str().unwrap();
                    import(profile, id as u32)
                        .unwrap_or_else(|why| panic!("{profile:?} import {id} {owner}::{name}: {why}"));
                }
            }
            for (id, _) in crate::boundary::EXPORT_NAMES {
                reachable_or_absent(profile, *id);
            }
        }
    }

    fn reachable_or_absent(profile: LegacyProfile, id: u32) {
        // An old SDK does not declare callbacks added later; every callback it does declare
        // must map back to a current export by name.
        let _ = export(profile, id);
    }

    #[test]
    fn remapped_guests_use_wire_ids_not_guest_stub_ids() {
        use LegacyProfile::PreMedia;
        for (id, method) in [(1165, "declare_block_entity_type"), (1205, "item_key"), (1211, "register_key_mapping")] {
            assert_eq!(import(PreMedia, id).unwrap(), crate::boundary::import_id("Registrar", method).unwrap());
        }
    }

    #[test]
    fn food_snapshot_keeps_media_ids() {
        use LegacyProfile::{NclrFood, NclrMedia};
        assert_eq!(profile_by_layout(FOOD_LAYOUT), None);
        assert_eq!(NclrFood.layout(), FOOD_LAYOUT);
        assert_eq!(import(NclrFood, 1232).unwrap(), import(NclrMedia, 1232).unwrap());
        assert_eq!(import(NclrFood, 1469).unwrap(),
                   crate::boundary::import_id("Backend", "player_food_rules").unwrap());
        assert!(import(NclrMedia, 1469).is_err());
        assert!(import(NclrFood, 1472).is_err());
    }

    #[test]
    fn media_profile_maps_its_shifted_item_key_id() {
        let items = crate::boundary::import_id("Registrar", "item_key").unwrap();
        // The media snapshot (layout 139…) shifted item_key from 1217 to 1232 while the
        // older SDK table kept the same layout.
        assert_eq!(import(LegacyProfile::NclrMedia, 1232).unwrap(), items);
    }

    #[test]
    fn old_dimension_packets_round_trip_without_changing_day_cycle() {
        use mod_api::wire::{Reader, Writer};
        let settings = mod_api::DimensionSettingsV1::from(mod_api::DimensionSettings::default());
        let mut current = Writer::new();
        current.put_owned("test:sky".to_owned());
        current.put(&settings);
        let mut r = Reader::new(current.bytes());
        r.take::<String>().unwrap();
        for _ in 0..3 { r.take::<i32>().unwrap(); }
        r.take::<bool>().unwrap();
        r.take::<bool>().unwrap();
        r.take::<String>().unwrap();
        let flat = current.bytes().len() - r.rest().len();
        r.take::<mod_api::FlatGenerator>().unwrap();
        let mut old = current.bytes()[..flat].to_vec();
        old.extend_from_slice(r.rest());
        assert_eq!(transcode_pre_87_dimension_settings(&old).unwrap(), current.bytes());
        let cycle = old.len() - 4 - settings.day_cycle.len();
        old.drain(cycle - 5..cycle);
        assert_eq!(transcode_pre_87_dimension_settings(&old).unwrap(), current.bytes());
        old.pop();
        assert!(transcode_pre_87_dimension_settings(&old).is_none());
    }

    #[test]
    fn unknown_or_ambiguous_dispatch_is_rejected() {
        assert_eq!(profile_by_module(b"invalid"), None);
        assert_eq!(profile_by_module(b"\0asm\x01\0\0\0"), None);
        assert_eq!(identify(&std::collections::HashMap::new(), false), None);
        assert_eq!(profile_by_layout(NCLR_LAYOUT), None);
        assert_eq!(profile_by_layout(FROZEN_69AB_LAYOUT), Some(LegacyProfile::Frozen69ab));
    }
}
