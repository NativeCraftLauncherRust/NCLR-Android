//! The runtime for wasm mods. Packages declaring `[wasm]` are grouped by their `[dependencies]`
//! (the same model as native mods: required and optional, semver on `horizon-mod.toml`
//! versions, one library copy shared by its dependents). Every refusal names its reason for the
//! Mods page.
mod calls;
pub mod compile_budget;
mod legacy_abi1;
#[cfg(all(test, unix))]
mod compile_budget_tests;
mod compile_child;
#[cfg(feature = "test-copy-probe")]
pub mod copy_probe;
#[cfg(feature = "runtime-fixture")]
pub mod fixture;
pub mod link;
mod load_times;
mod module_cache;
pub use compile_child::compile_child;
mod prepared;
mod registration_capabilities;
mod runtime;
pub mod standard_library;
// Why this thread's last guest call answered nothing, for the generated proxies' errors.
use runtime::{LoadCallFailure, take_refusal as wasm_call_refusal};
#[allow(
    dead_code,
    unused_variables,
    unused_mut,
    unsafe_op_in_unsafe_fn,
    clippy::all
)]
pub(crate) mod boundary {
    include!(concat!(env!("OUT_DIR"), "/wire_host_generated.rs"));
}
pub use runtime::{CallClass, WasmHandler, WasmMod};

#[cfg(any(test, feature = "test-copy-probe"))]
pub mod test_log;
#[cfg(test)]
mod test_stack;

pub(crate) trait NoAnswer {
    fn no_answer() -> Self;
}
impl<T: Default> NoAnswer for T {
    fn no_answer() -> Self {
        T::default()
    }
}
pub(crate) fn call_refused<E: From<(mod_api::Identifier, String)>>() -> E {
    E::from((
        mod_api::Identifier::parse("horizon:wasm_mod").expect("valid constant identifier"),
        "the mod's call didn't run".into(),
    ))
}

/// A hook a wasm mod may name but cannot be served yet: the load refuses by
/// name with the reason, as `alter_ground`'s inline check does, never a
/// silent skip past a subscription nothing would ever call.
pub(crate) fn native_only_hook(name: &str) -> Option<&'static str> {
    match name {
        // Stage 4a of arismoko/horizon#792 ships the general entity tick's native dispatch
        // only; the wasm adapter is stage 4b.
        "general_entity_tick" => Some(
            "general_entity_tick: general entity ticks are not yet available to wasm mods (the wasm adapter is #792's stage 4b)",
        ),
        // `http_get` is granted by a loaded native package's `[native] http`, which a wasm
        // package cannot declare: a wasm mod is refused the call and never answered.
        "http_response" => Some(
            "http_response: HTTP requests are native-only (`http_get` needs a native package's `[native] http`)",
        ),
        _ => None,
    }
}

use horizon_mod_package::dependencies;
use horizon_mod_package::manifest::Manifest;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::OnceLock;

/// One wasm mod as installed: its manifest and its checked `mod.wasm`.
pub struct WasmPackage {
    pub manifest: Manifest,
    pub module: Vec<u8>,
}

/// Why a wasm mod doesn't load, for the Mods page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// A required dependency isn't installed, or none installed matches its version.
    MissingDependency { dependency: String, version: String },
    /// The shared native/wasm resolver refused the dependency graph.
    DependencyOrder { reason: String },
    /// A dependency's installed `mod.wasm` isn't the one this mod was linked against.
    LinkedAgainst { dependency: String },
    /// Members of one group were built with different toolchains.
    Toolchain { found: String, group: String },
    /// A dependency of this mod was refused, so its group can't link.
    DependencyRefused { dependency: String },
    /// The mod declares engine internals, which wasm cannot access.
    Internals,
    /// The package's `mod.wasm` failed its checks.
    Package(String),
    /// The group could not instantiate, initialize or run.
    Runtime(String),
    /// The configured compilation setting or its file could not be applied.
    CompileSetting(compile_budget::SettingError),
    /// A module exceeded the compilation budget, without poisoning its cache.
    CompileTimeout {
        member: String,
        budget: compile_budget::CompileBudget,
    },
    /// Compilation could not run with its required deadline.
    CompileUnavailable {
        member: String,
        budget: compile_budget::CompileBudget,
        why: String,
    },
    /// The mod was compiled against another generated boundary core: the transport's rules or
    /// a hand-written codec changed, or it predates calls by name.
    Layout { built: u64, game: u64 },
    /// The mod calls or answers `call` (`Owner::method`), which this game changed (`changed`) or
    /// doesn't have: it was built against another version of that call. A missing call may be one
    /// this game dropped or one added after it, and the package records nothing that says which.
    Call { call: String, changed: bool },
    /// The mod imports `call` (`Owner::method`), a call wasm mods may no longer make (the system
    /// clipboard). A build with this game's mod API has no such call for wasm, so a mod that still
    /// uses it fails to compile and must drop the call.
    Denied { call: String },
    /// Two mods of one linked group were built against different mod APIs.
    MixedGroup { first: String, second: String },
    /// The game has no shared Rust standard library beside its executable.
    NoStd,
    /// A running group trapped or exhausted a resource limit.
    Stopped,
    /// Another thread owns a group whose import is running native code.
    Busy,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingDependency {
                dependency,
                version,
            } => {
                write!(f, "needs {dependency} {version}, which isn't installed")
            }
            Self::DependencyOrder { reason } => write!(f, "{reason}"),
            Self::LinkedAgainst { dependency } => {
                write!(f, "built against another build of {dependency}")
            }
            Self::Toolchain { found, group } => {
                write!(f, "built with {found}, its dependencies with {group}")
            }
            Self::DependencyRefused { dependency } => {
                write!(f, "its dependency {dependency} didn't load")
            }
            Self::Internals => write!(f, "internals access is native-only"),
            Self::Package(why) => write!(f, "{why}"),
            Self::Runtime(why) => write!(f, "{why}"),
            Self::CompileSetting(why) => write!(f, "{why}"),
            Self::CompileTimeout { member, budget } => {
                write!(f, "{member}: compilation time limit exceeded: {budget}")
            }
            Self::CompileUnavailable {
                member,
                budget,
                why,
            } => write!(
                f,
                "{member}: cannot enforce compilation budget {budget}: {why}; restore a private writable .horizon-cache/wasm directory and a working compiler executable"
            ),
            Self::Layout { .. } => write!(
                f,
                "built for another version of the mod API's transport; rebuild it (a wasm mod built before calls were linked by name needs one rebuild)"
            ),
            Self::Call {
                call,
                changed: true,
            } => write!(
                f,
                "built against another version of `{call}`, which this game changed: rebuild it"
            ),
            Self::Call {
                call,
                changed: false,
            } => write!(
                f,
                "calls `{call}`, which this game doesn't have: it was built for an older or newer game and needs a build for this one"
            ),
            Self::Denied { call } => write!(
                f,
                "imports `{call}`, which wasm mods may no longer use: rebuild it with this game's mod API, without calling it"
            ),
            Self::MixedGroup { first, second } => write!(
                f,
                "{first} and {second} share a linked group but were built against different mod APIs: rebuild them together"
            ),
            Self::NoStd => write!(f, "this game has no wasm standard library member"),
            Self::Stopped => write!(f, "stopped after a trap or resource limit"),
            Self::Busy => write!(f, "its wasm group is busy"),
        }
    }
}

impl Refusal {
    pub(crate) fn from_link(error: link::LinkError) -> Self {
        let module_file = |member: String| {
            member
                .strip_prefix("lib")
                .and_then(|name| name.strip_suffix(".so"))
                .filter(|name| *name != "std")
                .map_or_else(
                    || "horizon-wasm-std.wasm".to_owned(),
                    |id| format!("{id}:mod.wasm"),
                )
        };
        match error {
            link::LinkError::CompileTimeout { member, budget } => Self::CompileTimeout {
                member: module_file(member),
                budget,
            },
            link::LinkError::CompileUnavailable {
                member,
                budget,
                why,
            } => Self::CompileUnavailable {
                member: module_file(member),
                budget,
                why,
            },
            other => Self::Runtime(other.to_string()),
        }
    }
}

impl std::error::Error for Refusal {}

/// Splits the packages into groups: each mod with everything it depends on, transitively;
/// two mods sharing a dependency share its group, so a library has one copy. A mod whose
/// required dependency is missing, or whose linked hashes or toolchain disagree, is refused
/// with every mod depending on it.
fn groups(
    packages: &[WasmPackage],
    side: horizon_mod_package::manifest::Side,
) -> (Vec<Vec<usize>>, Vec<(String, Refusal)>) {
    let by_id: BTreeMap<&str, usize> = packages
        .iter()
        .enumerate()
        .map(|(i, p)| (p.manifest.id.as_str(), i))
        .collect();
    let mut refused: BTreeMap<usize, Refusal> = BTreeMap::new();
    let declared: Vec<_> = packages
        .iter()
        .map(|p| dependencies::from_manifest(&p.manifest.dependencies, side))
        .collect();
    // Engine internals are native-only. A mod dependency's internals stay inside the group.
    for (i, package) in packages.iter().enumerate() {
        if !package.manifest.internals.is_empty() {
            refused.insert(i, Refusal::Internals);
        }
    }
    propagate_refusals(&declared, &by_id, &mut refused);
    // Physical library ordering cannot be dropped or reversed by a manifest
    // dispatch override. Joint host validation owns version/rule checks; the
    // actual linked hashes and toolchains are still checked below.
    let order = loop {
        let active: Vec<_> = (0..packages.len())
            .filter(|i| !refused.contains_key(i))
            .collect();
        let inputs: Vec<_> = active
            .iter()
            .map(|&i| dependencies::Mod {
                id: &packages[i].manifest.id,
                version: &packages[i].manifest.version,
                has_api: true,
                code: true,
                dependencies: &declared[i],
            })
            .collect();
        match dependencies::resolve_links(&inputs) {
            Ok(resolution) => {
                break resolution
                    .order
                    .into_iter()
                    .map(|i| active[i])
                    .collect::<Vec<_>>();
            }
            Err(error) => {
                let reason = error.to_string();
                let owners: Vec<&str> = match &error {
                    dependencies::Error::Cycle { mods } => {
                        mods.iter().map(String::as_str).collect()
                    }
                    dependencies::Error::Duplicate(id) => vec![id],
                    dependencies::Error::Manifest { owner, .. }
                    | dependencies::Error::Missing { owner, .. }
                    | dependencies::Error::NoApi { owner, .. }
                    | dependencies::Error::CargoConflict { owner, .. }
                    | dependencies::Error::Version { owner, .. }
                    | dependencies::Error::Incompatible { owner, .. } => vec![owner],
                };
                for &i in &active {
                    if owners.contains(&packages[i].manifest.id.as_str()) {
                        let refusal = match &error {
                            dependencies::Error::Missing { target, .. }
                            | dependencies::Error::Version { target, .. } => {
                                Refusal::MissingDependency {
                                    dependency: target.clone(),
                                    version: declared[i]
                                        .iter()
                                        .find(|d| d.id == *target)
                                        .unwrap()
                                        .requirement
                                        .to_string(),
                                }
                            }
                            _ => Refusal::DependencyOrder {
                                reason: reason.clone(),
                            },
                        };
                        refused.insert(i, refusal);
                    }
                }
                propagate_refusals(&declared, &by_id, &mut refused);
            }
        }
    };

    for (i, package) in packages.iter().enumerate() {
        let wasm = package
            .manifest
            .wasm
            .as_ref()
            .expect("a wasm package declares [wasm]");
        for id in declared[i].iter().map(|dependency| &dependency.id) {
            let Some(&d) = by_id.get(id.as_str()) else {
                continue;
            };
            let dep = packages[d]
                .manifest
                .wasm
                .as_ref()
                .expect("a wasm package declares [wasm]");
            if wasm
                .linked()
                .get(id)
                .is_some_and(|hash| hash != dep.sha512())
            {
                refused.entry(i).or_insert(Refusal::LinkedAgainst {
                    dependency: id.clone(),
                });
            }
            if dep.toolchain() != wasm.toolchain() {
                refused.entry(i).or_insert(Refusal::Toolchain {
                    found: wasm.toolchain().into(),
                    group: dep.toolchain().into(),
                });
            }
        }
    }
    propagate_refusals(&declared, &by_id, &mut refused);
    // Union-find over the dependency edges of the mods that stay.
    let mut parent: Vec<usize> = (0..packages.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    for (i, dependencies) in declared
        .iter()
        .enumerate()
        .filter(|(i, _)| !refused.contains_key(i))
    {
        for id in dependencies.iter().map(|dependency| &dependency.id) {
            if let Some(&d) = by_id.get(id.as_str()).filter(|d| !refused.contains_key(d)) {
                let (a, b) = (root(&mut parent, i), root(&mut parent, d));
                parent[a] = b;
            }
        }
    }
    let mut by_root: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in (0..packages.len()).filter(|i| !refused.contains_key(i)) {
        by_root.entry(root(&mut parent, i)).or_default().push(i);
    }
    let groups = by_root
        .into_values()
        .map(|members| {
            order
                .iter()
                .copied()
                .filter(|i| members.contains(i))
                .collect()
        })
        .collect();
    let refused = refused
        .into_iter()
        .map(|(i, r)| (packages[i].manifest.id.clone(), r))
        .collect();
    (groups, refused)
}

/// A refused mod takes its dependents with it, until nothing changes.
fn propagate_refusals(
    declared: &[Vec<dependencies::Dependency>],
    by_id: &BTreeMap<&str, usize>,
    refused: &mut BTreeMap<usize, Refusal>,
) {
    loop {
        let before = refused.len();
        for (i, dependencies) in declared.iter().enumerate() {
            if refused.contains_key(&i) {
                continue;
            }
            if let Some(id) = dependencies
                .iter()
                .map(|dependency| &dependency.id)
                .find(|id| {
                    by_id
                        .get(id.as_str())
                        .is_some_and(|d| refused.contains_key(d))
                })
            {
                refused.insert(
                    i,
                    Refusal::DependencyRefused {
                        dependency: id.clone(),
                    },
                );
            }
        }
        if refused.len() == before {
            break;
        }
    }
}

static REFUSED: OnceLock<Vec<(String, Refusal)>> = OnceLock::new();
static INITIALIZED_REFUSALS: OnceLock<Vec<(String, Refusal)>> = OnceLock::new();

/// Report through the initialized game logger and the server owner's stdout.
/// A closed console pipe must not turn a mod refusal into a panic.
fn report_refusals(refused: &[(String, Refusal)], stdout: &mut impl std::io::Write) {
    for (id, why) in refused {
        log::warn!("wasm mod {id} refused: {why}");
        let _ = writeln!(stdout, "wasm mod {id} refused: {why}");
    }
}

/// The wasm mods refused at startup, each with its reason, for the Mods page.
pub fn refused() -> &'static [(String, Refusal)] {
    INITIALIZED_REFUSALS
        .get()
        .or_else(|| REFUSED.get())
        .map_or(&[], Vec::as_slice)
}

/// Whether this exact guest reported a different layout on its last startup.
pub fn layout_mismatch(id: &str, sha512: &str) -> bool {
    MODULES.get().is_some_and(|modules| {
        modules.iter().any(|(manifest, module)| {
            module.layout_mismatch
                && manifest.id == id
                && manifest
                    .wasm
                    .as_ref()
                    .is_some_and(|wasm| wasm.sha512() == sha512)
        })
    })
}

/// The current startup refusal or live trap/limit status, for a Mods-page entry.
pub fn refusal(id: &str) -> Option<Refusal> {
    refused()
        .iter()
        .find(|(owner, _)| owner == id)
        .map(|(_, why)| why.clone())
        .or_else(|| {
            MODULES
                .get()?
                .iter()
                .find(|(manifest, _)| manifest.id == id)
                .and_then(|(_, module)| module.is_stopped().then_some(Refusal::Stopped))
        })
}

/// Loads the wasm mods selected by the actual startup arguments, once at startup.
/// `player_dir` is the client's already resolved options directory, not the shared game/cache
/// directory. Dedicated startup reads properties in its game directory instead.
/// Refusals are reported and published for the Mods page and content filtering.
pub fn load_installed(
    launch: &horizon_mod_package::selection::LaunchArguments,
    player_dir: &Path,
) -> (Loaded, horizon_mod_package::selection::StartupPackages) {
    let game_dir = &launch.context.game_dir;
    let dev = &launch.context.dev_mods;
    let budget = compile_budget::CompileBudget::read(launch, player_dir);
    let mut cache = module_cache::ModuleCache::new(game_dir.join(module_cache::CACHE_DIR));
    if let Ok(budget) = budget.as_ref() {
        cache.budget = *budget;
    }
    let mod_list = horizon_mod_package::mod_list::ModList::load(game_dir);
    let memory_cap_mib = mod_list.wasm_memory_cap();
    let call_budget_ms = mod_list.wasm_call_budget();
    let enabled = mod_list.enabled;
    let packages_timer = load_times::timer(load_times::Phase::Packages);
    let installed: Vec<_> =
        horizon_mod_package::find(&game_dir.join(horizon_mod_package::mod_list::DIR))
            .into_iter()
            .chain(horizon_mod_package::find(
                &game_dir.join(horizon_mod_package::mod_list::NATIVE_DIR),
            ))
            .chain(dev.iter().cloned())
            .collect();
    let reads = horizon_mod_package::selection::StartupPackages::read(&installed);
    let mut refused: Vec<_> = reads
        .errors(&installed)
        .filter(|(id, _)| enabled.contains(id) || !dev.is_empty())
        .map(|(id, why)| (id, Refusal::Package(why)))
        .collect();
    let native: Vec<_> =
        horizon_mod_package::find(&game_dir.join(horizon_mod_package::mod_list::NATIVE_DIR))
            .into_iter()
            .chain(horizon_mod_package::find(
                &game_dir.join(horizon_mod_package::mod_list::DIR),
            ))
            .chain(std::env::current_exe().ok().into_iter().flat_map(|exe| {
                horizon_mod_package::find(
                    &exe.with_file_name(horizon_mod_package::mod_list::NATIVE_DIR),
                )
            }))
            .chain(dev.iter().cloned())
            .filter_map(|path| match reads.get(&path) {
                Some(Ok(package)) if package.is_native() => Some(package.clone()),
                Some(_) => None,
                None => horizon_mod_package::Package::read(&path)
                    .ok()
                    .filter(horizon_mod_package::Package::is_native)
                    .map(std::sync::Arc::new),
            })
            .collect();
    let packages: Vec<WasmPackage> =
        horizon_mod_package::selection::content_packages_with_snapshot(
            game_dir,
            &enabled,
            dev,
            Some(&reads),
        )
        .filter(|selected| selected.package.manifest.wasm.is_some())
        .filter_map(|selected| {
            if let Some(reason) = native.iter().find_map(|library| {
                horizon_mod_package::layouts::mixed_refusal(&selected.package, library)
            }) {
                refused.push((
                    selected.package.manifest.id.clone(),
                    Refusal::Package(reason),
                ));
                return None;
            }
            match selected.package.wasm(&selected.path) {
                Ok(module) => Some(WasmPackage {
                    manifest: selected.package.manifest.clone(),
                    module,
                }),
                Err(why) => {
                    refused.push((selected.package.manifest.id.clone(), Refusal::Package(why)));
                    None
                }
            }
        })
        .collect();
    // Release the duplicate native package list before compiling the first group.
    drop(native);
    drop(packages_timer);
    let mut loaded = match budget {
        Err(why) => Loaded {
            refused: packages
                .into_iter()
                .map(|package| (package.manifest.id, Refusal::CompileSetting(why.clone())))
                .collect(),
            ..Loaded::default()
        },
        Ok(_) => {
            let mut stds = standard_library::Inventory::installed();
            let loaded = stds.load(
                packages,
                Some(&cache),
                memory_cap_mib,
                call_budget_ms,
                launch.installation_side(),
            );
            let diagnostics = stds.diagnostics.join("\n");
            eprintln!("{diagnostics}");
            if let Err(error) =
                std::fs::write(game_dir.join("nclr-wasm-std-diagnostics.txt"), &diagnostics)
            {
                eprintln!("write wasm standard-library diagnostics: {error}");
            }
            loaded
        }
    };
    refused.append(&mut loaded.refused);
    report_refusals(&refused, &mut std::io::stdout().lock());
    let _ = REFUSED.set(refused.clone());
    loaded.refused = refused;
    let _ = MODULES.set(
        loaded
            .manifests
            .iter()
            .cloned()
            .zip(loaded.modules.iter().cloned())
            .collect(),
    );
    (loaded, reads)
}

/// Loaded wasm entries are installed in the same dispatch list as native entries.
#[derive(Default)]
pub struct Loaded {
    pub mods: Vec<mod_api::ModEntry>,
    pub manifests: Vec<Manifest>,
    pub refused: Vec<(String, Refusal)>,
    modules: Vec<WasmMod>,
}

impl Loaded {
    /// Diagnostic status for callers verifying the complete registration phase.
    pub fn stopped_modules(&self) -> Vec<&str> {
        self.modules
            .iter()
            .filter(|module| module.is_stopped())
            .map(|module| module.id())
            .collect()
    }
    /// Initializes programmatically loaded mods with the final inventory. Call once, at
    /// startup.
    pub fn initialize(
        &self,
        inventory: &[mod_api::PackageInfo],
    ) -> Result<(), Vec<(String, Refusal)>> {
        let refused = initialize_selected(self.manifests.iter().zip(&self.modules), inventory);
        if refused.is_empty() {
            Ok(())
        } else {
            Err(refused)
        }
    }
}

static MODULES: OnceLock<Vec<(Manifest, WasmMod)>> = OnceLock::new();

/// Supplies the complete native/content inventory after the game's dispatch order is installed,
/// before registration. Constructors and subscription queries run before this, as on native.
pub fn initialize(inventory: &[mod_api::PackageInfo]) {
    let mut refused = REFUSED.get().cloned().unwrap_or_default();
    let modules = MODULES.get().map_or(&[][..], Vec::as_slice);
    refused.extend(initialize_selected(
        modules.iter().map(|(manifest, module)| (manifest, module)),
        inventory,
    ));
    load_times::report(modules.len());
    let _ = INITIALIZED_REFUSALS.set(refused);
}
fn initialize_selected<'a>(
    modules: impl Iterator<Item = (&'a Manifest, &'a WasmMod)>,
    inventory: &[mod_api::PackageInfo],
) -> Vec<(String, Refusal)> {
    let _timer = load_times::timer(load_times::Phase::Initialize);
    let mut refused = Vec::new();
    for (manifest, module) in modules {
        if !initialize_modules(std::slice::from_ref(module), inventory) {
            module.disable();
            refused.push((
                manifest.id.clone(),
                Refusal::Runtime("initialization failed".into()),
            ));
        }
    }
    report_refusals(&refused, &mut std::io::stdout().lock());
    refused
}
fn initialize_modules(modules: &[WasmMod], inventory: &[mod_api::PackageInfo]) -> bool {
    let mut succeeded = true;
    for module in modules {
        succeeded &= module
            .call(
                CallClass::Load,
                boundary::Frame::default(),
                mod_api::wire::INIT,
                None,
                |w| w.put(inventory),
                |_| Ok(()),
            )
            .is_some();
    }
    succeeded
}

#[cfg(test)]
fn load_available_std(
    std: Option<&[u8]>,
    packages: Vec<WasmPackage>,
    cache: Option<&module_cache::ModuleCache>,
    memory_cap_mib: u32,
    call_budget_ms: u64,
    side: horizon_mod_package::manifest::Side,
) -> Loaded {
    match std {
        Some(std) => load_with_cache(std, packages, cache, memory_cap_mib, call_budget_ms, side),
        None => Loaded {
            refused: packages
                .into_iter()
                .map(|p| (p.manifest.id, Refusal::NoStd))
                .collect(),
            ..Loaded::default()
        },
    }
}

/// Loads `packages` with wasm32's whole 4 GiB as the groups' memory cap.
pub fn load(std_member: &[u8], packages: Vec<WasmPackage>) -> Loaded {
    load_with_cache(
        std_member,
        packages,
        None,
        horizon_mod_package::manifest::MAX_WASM_MEMORY_MIB,
        0,
        horizon_mod_package::manifest::Side::Both,
    )
}

/// Account for the explicit player choice before consulting group declarations.
fn group_call_budget(player: u64, manifests: &[(&str, &Manifest)]) -> u64 {
    let valid = |ms: &u64| (1..=horizon_mod_runtime::MAX_GUEST_CALL_BUDGET_MILLIS).contains(ms);
    if valid(&player) {
        return player;
    }
    manifests.iter()
        .filter_map(|(_, m)| m.wasm_call_budget_ms)
        .filter(valid)
        .max()
        .unwrap_or(500)
}

/// A group's memory, in MiB: the largest any member declares, else 1 GiB, within the instance's
/// cap. A declaration above the cap is lowered to it, not refused: the cap is the group memory's
/// hard maximum, and a guest that grows past it gets -1 from `memory.grow`, which a mod can
/// handle, where a load-time refusal ends the whole group.
fn group_memory(manifests: &[(&str, &Manifest)], cap_mib: u32) -> u32 {
    let declared = manifests
        .iter()
        .filter_map(|(_, manifest)| manifest.wasm_memory_mib)
        .max();
    if let Some(declared_mib) = declared.filter(|declared| *declared > cap_mib) {
        log::warn!(
            "wasm group {}: {declared_mib} MiB of memory declared (wasm_memory_mib), lowered to this instance's cap of {cap_mib} MiB (wasm.memory_cap_mib in horizon-mods.txt)",
            manifests
                .iter()
                .map(|(_, manifest)| manifest.id.as_str())
                .collect::<Vec<_>>()
                .join("+")
        );
    }
    declared
        .unwrap_or(runtime::DEFAULT_GROUP_MEMORY_MIB)
        .min(cap_mib)
}

fn load_with_cache(
    std_member: &[u8],
    packages: Vec<WasmPackage>,
    cache: Option<&module_cache::ModuleCache>,
    memory_cap_mib: u32,
    call_budget_ms: u64,
    side: horizon_mod_package::manifest::Side,
) -> Loaded {
    load_with_cache_multi(
        &[std_member],
        &["provided std".into()],
        packages,
        cache,
        memory_cap_mib,
        call_budget_ms,
        side,
        &mut Vec::new(),
    )
}

fn load_with_cache_multi(
    std_members: &[&[u8]],
    std_names: &[String],
    packages: Vec<WasmPackage>,
    cache: Option<&module_cache::ModuleCache>,
    memory_cap_mib: u32,
    call_budget_ms: u64,
    side: horizon_mod_package::manifest::Side,
    diagnostics: &mut Vec<String>,
) -> Loaded {
    let (groups, refused) = groups(&packages, side);
    let mut loaded = Loaded {
        refused,
        ..Loaded::default()
    };
    if groups.is_empty() {
        return loaded;
    }
    let mut packages = packages;
    if !loaded.refused.is_empty() {
        let mut needed = vec![false; packages.len()];
        for &i in groups.iter().flatten() {
            needed[i] = true;
        }
        for (package, keep) in packages.iter_mut().zip(needed) {
            if !keep {
                package.module = Vec::new();
            }
        }
    }
    let engine = match runtime::engine() {
        Ok(engine) => engine,
        Err(error) => {
            loaded.refused.extend(
                packages
                    .iter()
                    .map(|p| (p.manifest.id.clone(), Refusal::Runtime(error.to_string()))),
            );
            return loaded;
        }
    };
    for indices in groups {
        let names: Vec<_> = indices
            .iter()
            .map(|&i| format!("lib{}.so", packages[i].manifest.id))
            .collect();
        let manifests: Vec<_> = indices
            .iter()
            .zip(&names)
            .map(|(&i, name)| (name.as_str(), &packages[i].manifest))
            .collect();
        let call_budget_ms = group_call_budget(call_budget_ms, &manifests);
        let mod_members: Vec<_> = indices
            .iter()
            .zip(&names)
            .map(|(&i, name)| link::Member {
                name,
                module: &packages[i].module,
            })
            .collect();
        // Classify the SDK once per module, independent of package identity.
        let legacy_profiles: std::collections::HashMap<String, crate::legacy_abi1::LegacyProfile> =
            indices
                .iter()
                .zip(&names)
                .filter_map(|(&i, name)| {
                    crate::legacy_abi1::profile_by_module(&packages[i].module)
                        .map(|profile| (name.clone(), profile))
                })
                .collect();
        for (name, profile) in &legacy_profiles {
            diagnostics.push(format!("legacy numeric profile {profile:?} selected for {name}"));
        }
        let mut errors = Vec::new();
        let mut last_error = None;
        let mut chosen = None;
        // The same mod group may have been built by different rustc releases;
        // its core crate hash is part of the symbol name. Try every shipped
        // std and keep the first that links and subscribes cleanly.
        for (std_member, std_name) in std_members.iter().zip(std_names) {
            let mut members = Vec::with_capacity(mod_members.len() + 1);
            members.push(link::Member {
                name: "libstd.so",
                module: std_member,
            });
            members.extend(mod_members.iter().map(|member| link::Member {
                name: member.name,
                module: member.module,
            }));
            let attempt = WasmMod::instantiate_profiled(
                &engine,
                group_memory(&manifests, memory_cap_mib),
                &members,
                cache,
                &legacy_profiles,
                call_budget_ms,
            )
            .and_then(|mods| check_subscriptions(mods, indices.len()));
            match attempt {
                Ok(mods) => {
                    diagnostics.push(format!("group {} linked with {std_name}", names.join("+")));
                    chosen = Some(mods);
                    break;
                }
                Err(why) => {
                    let message = format!("{std_name}: {why:?}: {why}");
                    diagnostics.push(message.clone());
                    errors.push(message);
                    last_error = Some(why);
                }
            }
        }
        // Groups partition the packages. Keep input bytes through all std retries,
        // then release them before compiling the next group, even on failure.
        for &i in &indices {
            packages[i].module = Vec::new();
        }
        match chosen {
            Some(mods) => {
                for (module, i) in mods.into_iter().zip(indices) {
                    let manifest = packages[i].manifest.clone();
                    let id = Box::leak(manifest.id.clone().into_boxed_str());
                    loaded.modules.push(module.clone());
                    loaded
                        .mods
                        .push(mod_api::ModEntry::wasm(id, Box::new(module)));
                    loaded.manifests.push(manifest);
                }
            }
            None => {
                let why = if std_members.len() == 1 {
                    last_error.unwrap_or_else(|| {
                        Refusal::Runtime("no shipped wasm std member linked".into())
                    })
                } else {
                    Refusal::Runtime(format!(
                        "all wasm standard-library candidates failed | {}",
                        errors.join(" | ")
                    ))
                };
                loaded.refused.extend(
                    indices
                        .into_iter()
                        .map(|i| (packages[i].manifest.id.clone(), why.clone())),
                );
            }
        }
    }
    loaded
}

fn check_subscriptions(mods: Vec<WasmMod>, expected: usize) -> Result<Vec<WasmMod>, Refusal> {
    if mods.len() != expected {
        return Err(Refusal::Runtime("missing mod boundary exports".into()));
    }
    let _timer = load_times::timer(load_times::Phase::Subscribe);
    let mut checked = Vec::new();
    for mut module in mods {
        let subscriptions: mod_api::wire::SubscribedAnswer = module
            .call_at_load(
                boundary::Frame::default(),
                boundary::SUBSCRIBED,
                |_| {},
                |r| r.take(),
            )
            .map_err(|failure| {
                Refusal::Runtime(match failure {
                    LoadCallFailure::Failed(why) => {
                        format!("`Hooks::subscribed` call failed: {why}")
                    }
                    LoadCallFailure::Undecodable(why) => {
                        format!("`Hooks::subscribed` call answered broken subscription data: {why}")
                    }
                })
            })?;
        registration_capabilities::check(&subscriptions)?;
        module
            .check_prepared_hooks(
                &subscriptions
                    .iter()
                    .map(|(name, _, _)| boundary::hook_id(name))
                    .collect::<Vec<_>>(),
            )
            .map_err(Refusal::Runtime)?;
        let names: Vec<String> = subscriptions
            .iter()
            .map(|(name, _, _)| name.clone())
            .collect();
        module.listeners = subscriptions
            .into_iter()
            .filter_map(|(name, priority, receive_cancelled)| {
                boundary::hook_id(&name).map(|hook| mod_api::Listener {
                    hook: Some(hook),
                    priority,
                    receive_cancelled,
                })
            })
            .collect::<Vec<_>>()
            .leak();
        // The ground provider runs on the worldgen workers, a contract wasm lacks yet.
        if names.iter().any(|name| name == "alter_ground") {
            return Err(Refusal::Runtime(
                "alter_ground: worldgen ground providers are not yet available to wasm mods".into(),
            ));
        }
        // A hook the wasm side cannot serve yet refuses the load by
        // name with its reason, never a silent skip past a dead
        // subscription.
        if let Some(reason) = names.iter().find_map(|name| native_only_hook(name)) {
            return Err(Refusal::Runtime(reason.into()));
        }
        module.subscribed = boundary::subscriptions_of("wasm mod", names);
        checked.push(module);
    }
    Ok(checked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wasm_mod_using_the_general_entity_tick_is_refused_by_name() {
        // The reason names the hook and the follow-up, as `alter_ground`'s
        // inline refusal does; nothing else the API names refuses here.
        let reason = native_only_hook("general_entity_tick").unwrap();
        assert!(reason.starts_with("general_entity_tick:"));
        assert!(reason.contains("stage 4b"));
        assert_eq!(native_only_hook("entity_tick_pre"), None);
        assert_eq!(native_only_hook("alter_ground"), None);
    }

    #[test]
    fn a_wasm_mod_answering_http_responses_is_refused_by_name() {
        // `http_get`'s grant is a compiled native package's `[native] http`, which no wasm
        // package has: its answer hook is native-only too.
        let reason = native_only_hook("http_response").unwrap();
        assert!(reason.starts_with("http_response:"));
    }

    #[test]
    fn missing_std_reports_mod_and_reason_to_console_and_logger() {
        use crate::test_log::{CAPTURE, capture_logs};
        capture_logs();
        let mut console = Vec::new();
        let loaded = load_available_std(
            None,
            vec![package("missing_std_mod", "1.0.0", "", 'a', "t", "")],
            None,
            horizon_mod_package::manifest::MAX_WASM_MEMORY_MIB,
            0,
            horizon_mod_package::manifest::Side::Both,
        );
        assert!(loaded.mods.is_empty());
        assert!(matches!(loaded.refused[0].1, Refusal::NoStd));
        report_refusals(&loaded.refused, &mut console);
        let expected =
            "wasm mod missing_std_mod refused: this game has no wasm standard library member";
        assert_eq!(String::from_utf8(console).unwrap(), format!("{expected}\n"));
        assert!(
            CAPTURE
                .0
                .lock()
                .unwrap()
                .iter()
                .any(|line| line == expected)
        );
    }

    #[test]
    #[ignore = "daily"]
    fn repeated_development_paths_are_refused() {
        const CHILD_ROOT: &str = "HORIZON_DUPLICATE_DEV_TEST_ROOT";
        let Some(root) = std::env::var_os(CHILD_ROOT) else {
            // Relocate the harness so its standard-library lookup and native discovery
            // cannot touch the real build output. The loader's global install is child-only.
            let executable = std::env::current_exe().unwrap();
            let root = tempfile::tempdir_in(executable.parent().unwrap()).unwrap();
            let harness = root.path().join("duplicate-dev-test");
            std::fs::hard_link(executable, &harness).unwrap();
            std::fs::write(
                root.path().join("horizon-wasm-std.wasm"),
                b"\0asm\x01\0\0\0",
            )
            .unwrap();
            let status = std::process::Command::new(harness)
                .args([
                    "--exact",
                    "tests::repeated_development_paths_are_refused",
                    "--ignored",
                    "--nocapture",
                ])
                .env(CHILD_ROOT, root.path())
                .status()
                .unwrap();
            assert!(status.success());
            return;
        };
        let root = std::path::PathBuf::from(root);
        let path = root.join("duplicate_dev");
        std::fs::create_dir(&path).unwrap();
        let module = wat::parse_str(
            r#"(module (@custom "dylink.0" "\01\04\00\00\00\00")
                (func (export "horizon_layout"))
                (func (export "horizon_in"))
                (func (export "horizon_hook")))"#,
        )
        .unwrap();
        std::fs::write(path.join("mod.wasm"), &module).unwrap();
        std::fs::write(
            path.join("horizon-mod.toml"),
            format!(
                "id='duplicate_dev'\nname='Duplicate'\nversion='1.0.0'\napi='0.2'\ncapabilities=['registries']\n[wasm]\nsha512='{}'\ntoolchain='test'\nbuilt_with='test'\n",
                horizon_mod_package::manifest::sha512_of(&module)
            ),
        )
        .unwrap();
        let argument = path.to_str().unwrap().to_owned();
        let launch = horizon_mod_package::selection::LaunchArguments::parse(
            [
                "--dev-mod".to_owned(),
                argument.clone(),
                "--dev-mod".to_owned(),
                argument,
            ]
            .into_iter(),
            &root,
            &root,
            None,
        )
        .unwrap();
        let (loaded, _) = load_installed(&launch, &root);
        assert!(loaded.mods.is_empty());
        assert_eq!(loaded.refused.len(), 2);
        assert!(loaded.refused.iter().all(|(id, refusal)| {
            id == "duplicate_dev" && matches!(refusal, Refusal::DependencyOrder { .. })
        }));
    }

    #[test]
    fn installed_wasm_mixin_refuses_by_name() {
        let root = std::env::temp_dir().join(format!("wasm-mixin-{}", std::process::id()));
        let package = root.join("bad_mixin");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(package.join("horizon-mod.toml"), format!(
            "id = 'bad_mixin'\nname = 'Bad mixin'\nversion = '1.0.0'\napi = '0.2'\ncapabilities = ['registries']\n[wasm]\nsha512 = '{}'\ntoolchain = 'test'\nbuilt_with = 'test'\n[[native.mixin]]\nid = 'patch'\ntarget = 'game::tick'\nkind = 'HEAD'\nhelper = 'src/patch.rs'\n", "a".repeat(128)
        )).unwrap();
        let launch = horizon_mod_package::selection::LaunchArguments::parse(
            ["--dev-mod".to_owned(), package.to_str().unwrap().to_owned()].into_iter(),
            &root,
            &root,
            None,
        )
        .unwrap();
        let (loaded, _) = load_installed(&launch, &root);
        assert!(
            loaded.refused.iter().any(|(id, reason)| id == "bad_mixin"
                && reason
                    .to_string()
                    .contains("only [native] tables compile game code")),
            "{:?}",
            loaded.refused
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn load_refuses_prepared_subscription_without_exports() {
        crate::test_stack::on_guest_stack(|| {
            let std =
                wat::parse_str(r#"(module (@custom "dylink.0" "\01\04\00\00\00\00"))"#).unwrap();
            let mut subscriptions = mod_api::wire::Writer::new();
            subscriptions.put(&vec![("can_equip".to_owned(), 0i32, false)]);
            let stores = subscriptions
                .bytes()
                .iter()
                .enumerate()
                .map(|(i, b)| format!("i32.const {} i32.const {b} i32.store8 ", 1024 + i))
                .collect::<String>();
            let mut package = package("missing_prepared", "1.0.0", "", 'a', "t", "");
            package.module = wat::parse_str(format!(
                r#"(module
                (@custom "dylink.0" "\01\04\00\00\00\00")
                (import "env" "memory" (memory 1))
                (func (export "horizon_layout") (result i64) i64.const {})
                (func (export "horizon_in") (param i32) (result i32) i32.const 512)
                (func (export "horizon_hook") (param i32) (result i64) {})
            )"#,
                *mod_api::wire::LAYOUT,
                crate::calls::answering::<&str>(
                    &[],
                    &format!(
                        "{stores} i64.const {}",
                        (1024u64 << 32) | subscriptions.bytes().len() as u64
                    )
                )
            ))
            .unwrap();
            let loaded = load(&std, vec![package]);
            assert!(loaded.mods.is_empty());
            assert_eq!(loaded.refused.len(), 1);
            let reason = loaded.refused[0].1.to_string();
            assert!(
                reason.contains("can_equip") && reason.contains("prepare_can_equip"),
                "{reason}"
            );
        });
    }

    /// The minimal std member a hand-written guest links against.
    fn subscription_std() -> Vec<u8> {
        wat::parse_str(r#"(module (@custom "dylink.0" "\01\04\00\00\00\00"))"#).unwrap()
    }

    /// A guest answering `CALLS` as a current mod and running `body` for every other
    /// hook, with the given `horizon_layout`.
    fn subscription_guest(layout: u64, body: &str) -> Vec<u8> {
        subscription_guest_abi(layout, body, None)
    }

    /// The same guest with an explicit `horizon_mod_abi` export. An incompatible
    /// ABI is needed to exercise the strict layout refusal under NclRf, because a
    /// missing export means legacy ABI 1 and is accepted across layout changes.
    fn subscription_guest_abi(layout: u64, body: &str, mod_abi: Option<u32>) -> Vec<u8> {
        let mod_abi = mod_abi
            .map(|abi| format!(r#"(func (export "horizon_mod_abi") (result i32) i32.const {abi})"#))
            .unwrap_or_default();
        wat::parse_str(format!(
            r#"(module
                (@custom "dylink.0" "\01\04\00\00\00\00")
                (import "env" "memory" (memory 1))
                {mod_abi}
                (func (export "horizon_layout") (result i64) i64.const {layout})
                (func (export "horizon_in") (param i32) (result i32) i32.const 512)
                (func (export "horizon_hook") (param i32) (result i64) {})
            )"#,
            crate::calls::answering::<&str>(&[], body),
        ))
        .unwrap()
    }

    #[test]
    fn undecodable_subscriptions_are_broken_data_not_outdated() {
        crate::test_stack::on_guest_stack(|| {
            // Four 0xff bytes: a list length no buffer of that size can hold.
            let stores = [0xffu8; 4]
                .iter()
                .enumerate()
                .map(|(i, b)| format!("i32.const {} i32.const {b} i32.store8 ", 1024 + i))
                .collect::<String>();
            let mut package = package("garbage_subscriptions", "1.0.0", "", 'b', "t", "");
            package.module = subscription_guest(
                *mod_api::wire::LAYOUT,
                &format!("{stores} i64.const {}", (1024u64 << 32) | 4),
            );
            let loaded = load(&subscription_std(), vec![package]);
            assert!(loaded.mods.is_empty());
            assert_eq!(loaded.refused.len(), 1);
            assert!(matches!(loaded.refused[0].1, Refusal::Runtime(_)));
            let reason = loaded.refused[0].1.to_string();
            assert!(reason.contains("`Hooks::subscribed`"), "{reason}");
            assert!(reason.contains("broken subscription data"), "{reason}");
            assert!(!reason.contains("rebuild"), "{reason}");
        });
    }

    #[test]
    fn a_trapping_subscription_call_names_the_call_and_the_trap() {
        crate::test_stack::on_guest_stack(|| {
            let mut package = package("trapping_subscriptions", "1.0.0", "", 'c', "t", "");
            package.module = subscription_guest(*mod_api::wire::LAYOUT, "unreachable");
            let loaded = load(&subscription_std(), vec![package]);
            assert!(loaded.mods.is_empty());
            assert_eq!(loaded.refused.len(), 1);
            assert!(matches!(loaded.refused[0].1, Refusal::Runtime(_)));
            let reason = loaded.refused[0].1.to_string();
            assert!(
                reason.contains("`Hooks::subscribed` call failed"),
                "{reason}"
            );
            assert!(reason.contains("unreachable"), "{reason}");
            assert!(!reason.contains("broken subscription data"), "{reason}");
            assert!(!reason.contains("rebuild"), "{reason}");
        });
    }

    #[test]
    fn a_layout_mismatch_still_advises_rebuilding() {
        crate::test_stack::on_guest_stack(|| {
            let mut package = package("outdated_layout", "1.0.0", "", 'd', "t", "");
            package.module = subscription_guest_abi(*mod_api::wire::LAYOUT ^ 1, "i64.const 0", Some(0));
            let loaded = load(&subscription_std(), vec![package]);
            assert!(loaded.mods.is_empty());
            assert_eq!(loaded.refused.len(), 1);
            assert!(matches!(loaded.refused[0].1, Refusal::Layout { .. }));
            let reason = loaded.refused[0].1.to_string();
            assert!(reason.contains("rebuild it"), "{reason}");
        });
    }

    fn package(
        id: &str,
        version: &str,
        deps: &str,
        sha: char,
        toolchain: &str,
        linked: &str,
    ) -> WasmPackage {
        let text = format!(
            "id = \"{id}\"\nname = \"{id}\"\nversion = \"{version}\"\napi = \"0.2\"\ncapabilities = [\"registries\"]\n\n[dependencies]\n{deps}\n[wasm]\nsha512 = \"{}\"\ntoolchain = \"{toolchain}\"\nbuilt_with = \"test\"\n{linked}",
            sha.to_string().repeat(128)
        );
        WasmPackage {
            manifest: Manifest::parse(&text).unwrap(),
            module: Vec::new(),
        }
    }

    fn declaring(id: &str, sha: char, memory_mib: Option<u32>) -> WasmPackage {
        let mut package = package(id, "1.0.0", "", sha, "t", "");
        package.manifest.wasm_memory_mib = memory_mib;
        package
    }

    #[test]
    fn the_player_can_lower_or_raise_the_group_call_budget() {
        let mut a = declaring("first", 'a', None);
        let mut b = declaring("second", 'b', None);
        assert_eq!(group_call_budget(0, &[("a", &a.manifest)]), 500);
        a.manifest.wasm_call_budget_ms = Some(8000);
        b.manifest.wasm_call_budget_ms = Some(2000);
        let group = [("a", &a.manifest), ("b", &b.manifest)];
        assert_eq!(group_call_budget(0, &group), 8000);
        assert_eq!(group_call_budget(500, &group), 500);
        assert_eq!(group_call_budget(60000, &group), 60000);
        assert_eq!(group_call_budget(60001, &group), 8000);
    }

    #[test]
    fn a_group_takes_its_largest_declared_memory_within_the_instance_cap() {
        let library = declaring("big_lib", 'a', Some(2048));
        let addon = declaring("addon", 'b', Some(1536));
        let plain = declaring("plain", 'c', None);
        let group = |members: &[&WasmPackage]| -> u32 {
            let manifests: Vec<_> = members.iter().map(|p| ("member", &p.manifest)).collect();
            group_memory(&manifests, 4096)
        };
        assert_eq!(group(&[&plain]), 2048);
        assert_eq!(group(&[&library, &addon, &plain]), 2048);
        assert_eq!(group_memory(&[("member", &plain.manifest)], 512), 512);
    }

    #[test]
    fn a_declared_need_above_the_instance_cap_is_lowered_to_the_cap() {
        let library = declaring("big_lib", 'a', Some(2048));
        let manifests = [("libbig_lib.so", &library.manifest)];
        assert_eq!(group_memory(&manifests, 1024), 1024);
        assert_eq!(group_memory(&manifests, 4096), 2048);
    }

    fn ids(packages: &[WasmPackage], groups: &[Vec<usize>]) -> Vec<Vec<String>> {
        groups
            .iter()
            .map(|g| g.iter().map(|&i| packages[i].manifest.id.clone()).collect())
            .collect()
    }

    #[test]
    fn mods_sharing_a_library_share_one_group_in_dependency_order() {
        let packages = vec![
            package("b", "1.0.0", "lib = \"^1\"", 'b', "t", ""),
            package("lib", "1.2.0", "", 'a', "t", ""),
            package("e", "1.0.0", "lib = \"^1\"", 'c', "t", ""),
            package("alone", "1.0.0", "", 'd', "t", ""),
        ];
        let (groups, refused) = groups(&packages, horizon_mod_package::manifest::Side::Both);
        assert!(refused.is_empty());
        assert_eq!(
            ids(&packages, &groups),
            [vec!["lib", "b", "e"], vec!["alone"]]
        );
    }

    #[test]
    fn bundle_ties_and_cycle_refusals_match_the_native_resolver() {
        let packages = vec![
            package("z", "1", "lib = '^1'", 'b', "t", ""),
            package("lib", "1.2", "", 'a', "t", ""),
            package("a", "1", "lib = '^1'", 'c', "t", ""),
        ];
        let (group, refused) = groups(&packages, horizon_mod_package::manifest::Side::Both);
        assert!(refused.is_empty());
        assert_eq!(ids(&packages, &group), [vec!["lib", "z", "a"]]);
        let declared: Vec<_> = packages
            .iter()
            .map(|p| {
                dependencies::from_manifest(
                    &p.manifest.dependencies,
                    horizon_mod_package::manifest::Side::Both,
                )
            })
            .collect();
        let native: Vec<_> = packages
            .iter()
            .zip(&declared)
            .map(|(p, dependencies)| dependencies::Mod {
                id: &p.manifest.id,
                version: &p.manifest.version,
                has_api: true,
                code: true,
                dependencies,
            })
            .collect();
        assert_eq!(group[0], dependencies::resolve(&native).unwrap().order);
        let cyclic = vec![
            package("a", "1", "b = '^1'", 'a', "t", ""),
            package("b", "1", "a = '^1'", 'b', "t", ""),
            package("user", "1", "a = '^1'", 'c', "t", ""),
            package("free", "1", "", 'd', "t", ""),
        ];
        let (group, refused) = groups(&cyclic, horizon_mod_package::manifest::Side::Both);
        assert_eq!(ids(&cyclic, &group), [vec!["free"]]);
        assert!(
            matches!(&refused[0].1, Refusal::DependencyOrder { reason } if reason.contains("a -> b -> a"))
        );
        assert!(matches!(&refused[1].1, Refusal::DependencyOrder { .. }));
        assert!(matches!(&refused[2].1, Refusal::DependencyRefused { .. }));
    }

    #[test]
    fn a_missing_required_dependency_refuses_the_mod_and_its_dependents() {
        let packages = vec![
            package("lib", "2.0.0", "", 'a', "t", ""),
            package("b", "1.0.0", "missing = \"^1\"", 'b', "t", ""),
            package(
                "e",
                "1.0.0",
                "b = \"^1\"\nextra = { version = \"^1\", optional = true }",
                'c',
                "t",
                "",
            ),
        ];
        let (groups, refused) = groups(&packages, horizon_mod_package::manifest::Side::Both);
        assert_eq!(ids(&packages, &groups), [vec!["lib"]]);
        assert_eq!(
            refused,
            [
                (
                    "b".to_string(),
                    Refusal::MissingDependency {
                        dependency: "missing".into(),
                        version: "^1".into()
                    }
                ),
                (
                    "e".to_string(),
                    Refusal::DependencyRefused {
                        dependency: "b".into()
                    }
                ),
            ]
        );
    }

    #[test]
    fn declared_internals_refuse_the_mod_and_its_dependents() {
        let packages = vec![
            package(
                "deep",
                "1.0.0",
                "",
                'a',
                "t",
                "[[internals]]\npath = \"Game::world\"\nkind = \"field\"\nhash = \"h\"\n",
            ),
            package("user", "1.0.0", "deep = \"^1\"", 'b', "t", ""),
            package("typed", "1.0.0", "", 'c', "t", ""),
        ];
        let (groups, refused) = groups(&packages, horizon_mod_package::manifest::Side::Both);
        assert_eq!(ids(&packages, &groups), [vec!["typed"]]);
        assert_eq!(
            refused,
            [
                ("deep".to_string(), Refusal::Internals),
                (
                    "user".to_string(),
                    Refusal::DependencyRefused {
                        dependency: "deep".into()
                    }
                ),
            ]
        );
        assert_eq!(
            Refusal::Internals.to_string(),
            "internals access is native-only"
        );
    }

    #[test]
    fn another_build_of_a_dependency_or_toolchain_is_refused() {
        let linked = format!("[wasm.linked]\nlib = \"{}\"\n", "f".repeat(128));
        let packages = vec![
            package("lib", "1.0.0", "", 'a', "t", ""),
            package("b", "1.0.0", "lib = \"^1\"", 'b', "t", &linked),
            package("e", "1.0.0", "lib = \"^1\"", 'c', "other", ""),
        ];
        let (_, refused) = groups(&packages, horizon_mod_package::manifest::Side::Both);
        assert_eq!(
            refused,
            [
                (
                    "b".to_string(),
                    Refusal::LinkedAgainst {
                        dependency: "lib".into()
                    }
                ),
                (
                    "e".to_string(),
                    Refusal::Toolchain {
                        found: "other".into(),
                        group: "t".into()
                    }
                ),
            ]
        );
    }
}

#[cfg(test)]
mod mixed_install_tests {
    use super::*;
    #[test]
    fn malformed_layout_retains_identity() {
        let why = refusal("malformed");
        assert!(why.contains("layouts.json is malformed"), "{why}");
    }
    fn refusal(hash: &str) -> String {
        let root = tempfile::tempdir().unwrap().keep();
        let addon = root.join("addon");
        let library = root.join("lib");
        std::fs::create_dir_all(&addon).unwrap();
        std::fs::create_dir_all(library.join("src")).unwrap();
        let header = |id| {
            format!("id='{id}'\nname='{id}'\nversion='1'\napi='0.2'\ncapabilities=['registries']\n")
        };
        let module = b"\x00\x61\x73\x6d\x01\x00\x00\x00\x00\x0f\x08\x64\x79\x6c\x69\x6e\x6b\x2e\x30\x01\x04\x00\x00\x00\x00\x01\x04\x01\x60\x00\x00\x03\x02\x01\x00\x07\x2e\x03\x0e\x68\x6f\x72\x69\x7a\x6f\x6e\x5f\x6c\x61\x79\x6f\x75\x74\x00\x00\x0a\x68\x6f\x72\x69\x7a\x6f\x6e\x5f\x69\x6e\x00\x00\x0c\x68\x6f\x72\x69\x7a\x6f\x6e\x5f\x68\x6f\x6f\x6b\x00\x00\x0a\x04\x01\x02\x00\x0b";
        std::fs::write(addon.join("mod.wasm"), module).unwrap();
        std::fs::write(
            addon.join("horizon-mod.toml"),
            format!(
                "{}[dependencies]\nlib='*'\n[wasm]\nsha512='{}'\ntoolchain='t'\nbuilt_with='t'\n",
                header("addon"),
                horizon_mod_package::manifest::sha512_of(module)
            ),
        )
        .unwrap();
        std::fs::write(
            library.join("horizon-mod.toml"),
            format!(
                "{}[native]\ngame='26.3'\nhorizon='{}'\nmixins='{}'\n",
                header("lib"),
                "a".repeat(40),
                "b".repeat(40)
            ),
        )
        .unwrap();
        std::fs::write(
            library.join("Cargo.toml"),
            "[package]\nname='lib'\nversion='1.0.0'\n",
        )
        .unwrap();
        std::fs::write(library.join("src/lib.rs"), "pub fn run() {}\n").unwrap();
        std::fs::write(
            addon.join("layouts.json"),
            br#"{"lib":{"T":"0123456789abcdef"}}"#,
        )
        .unwrap();
        std::fs::write(
            library.join("layouts.json"),
            format!(r#"{{"lib":{{"T":"{hash}"}}}}"#),
        )
        .unwrap();
        if hash == "malformed" {
            std::fs::write(addon.join("layouts.json"), b"{").unwrap();
            std::fs::write(library.join("layouts.json"), b"{}").unwrap();
        }
        let launch = horizon_mod_package::selection::LaunchArguments::parse(
            [
                "--dev-mod".to_owned(),
                addon.to_str().unwrap().to_owned(),
                "--dev-mod".to_owned(),
                library.to_str().unwrap().to_owned(),
            ]
            .into_iter(),
            &root,
            &root,
            None,
        )
        .unwrap();
        let (loaded, _) = load_installed(&launch, &root);
        std::fs::remove_dir_all(root).unwrap();
        assert!(loaded.mods.is_empty());
        assert_eq!(loaded.refused.len(), 1);
        assert_eq!(loaded.refused[0].0, "addon");
        loaded.refused[0].1.to_string()
    }
    #[test]
    fn wasm_to_native_layout_mismatch_names_the_type() {
        assert_eq!(
            refusal("1123456789abcdef"),
            "addon: layout mismatch in library lib for type T"
        );
    }
    #[test]
    fn wasm_to_native_matching_layout_is_still_unsupported() {
        assert_eq!(
            refusal("0123456789abcdef"),
            "lib is a native mod; wasm mod addon depends on it: mixed native and wasm dependencies aren't supported yet"
        );
    }
}

/// Resolve generated boundary operations for hand-written guest integration fixtures.
#[cfg(feature = "listener-fixture")]
pub fn fixture_import_id(owner: &str, method: &str) -> Option<u32> {
    boundary::import_id(owner, method)
}
/// Resolve generated hook operations for hand-written guest integration fixtures.
#[cfg(feature = "listener-fixture")]
pub fn fixture_export_id(owner: &str, method: &str) -> Option<u32> {
    boundary::export_id(owner, method)
}

/// The private compiler cache key under the production engine configuration, for executable
/// smoke tests of the hidden compiler entry.
#[cfg(feature = "runtime-fixture")]
pub fn compile_child_key(bytes: &[u8]) -> Result<String, String> {
    let engine = runtime::engine().map_err(|error| error.to_string())?;
    Ok(module_cache::ModuleCache::key(&engine, bytes))
}
