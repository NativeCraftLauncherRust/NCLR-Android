//! Release checks through the production loader, with Pulley as on iOS.
use horizon_mod_package::manifest::Package;
use horizon_mod_wasm::{WasmPackage, link, standard_library::Inventory};
use std::path::Path;

struct Logger;
impl log::Log for Logger {
    fn enabled(&self, _: &log::Metadata) -> bool { true }
    fn log(&self, record: &log::Record) {
        // Traps during initialize/registration are reported through this channel by the
        // runtime. Without a logger the verifier would only say "stopped modules".
        eprintln!("{}: {}", record.level(), record.args());
    }
    fn flush(&self) {}
}
static LOGGER: Logger = Logger;

fn verify(args: &[String]) -> Result<(), String> {
    let directory = args
        .first()
        .ok_or("usage: nclr-wasm-verify std-directory [--legacy file] [package.hmod ...]")?;
    let mut load_only = false;
    let mut packages = Vec::new();
    let mut infos = Vec::new();
    let mut legacy = Path::new(directory).with_file_name("horizon-wasm-std.wasm");
    let mut paths = args[1..].iter();
    while let Some(path) = paths.next() {
        if path == "--load-only" {
            load_only = true;
            continue;
        }
        if path == "--legacy" {
            legacy = paths.next().ok_or("--legacy needs a file")?.into();
            continue;
        }
        let path = Path::new(path);
        let package =
            Package::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
        let module = package
            .wasm(path)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let manifest = package.manifest;
        infos.push(mod_api::PackageInfo::new(
            manifest.id.clone(),
            manifest.version.clone(),
            mod_api::PackageKind::Code,
            mod_api::Side::Both,
            vec![manifest.id.clone()],
            Vec::new(),
        ));
        packages.push(WasmPackage { manifest, module });
    }
    let mut inventory = Inventory::read(Path::new(directory), &legacy);
    for line in &inventory.diagnostics {
        println!("{line}");
    }
    if inventory.members.is_empty() {
        return Err("no valid standard-library candidates".into());
    }
    let mut config = wasmtime::Config::new();
    config
        .target("pulley64")
        .map_err(|error| error.to_string())?;
    config.wasm_threads(false).shared_memory(false);
    let engine = wasmtime::Engine::new(&config).map_err(|error| error.to_string())?;
    if !load_only {
        let mut expected = std::fs::read_dir(directory)
            .map_err(|error| error.to_string())?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "wasm"))
            .collect::<Vec<_>>();
        if legacy.is_file() {
            expected.push(legacy.clone());
        }
        for path in expected {
            let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
            wasmparser::Validator::new()
                .validate_all(&bytes)
                .map_err(|error| format!("invalid wasm {}: {error}", path.display()))?;
            link::Group::link(
                &engine,
                &[link::Member {
                    name: "libstd.so",
                    module: &bytes,
                }],
            )
            .map_err(|error| format!("{}: {error}", path.display()))?;
            println!("shared-library link passed {}", path.display());
        }
    }
    if !packages.is_empty() {
        let loaded = inventory.load_packages(packages);
        for line in &inventory.diagnostics {
            println!("{line}");
        }
        if !loaded.refused.is_empty() {
            return Err(format!("package load refused: {:?}", loaded.refused));
        }
        loaded
            .initialize(&infos)
            .map_err(|errors| format!("package initialization refused: {errors:?}"))?;
        println!(
            "package linking, API and initialization passed for {} packages",
            loaded.mods.len()
        );
        // Hash registration is not initialization: the real game runs
        // Hooks::register through install_parts after initialize. A wrong legacy import
        // table can link and initialize yet panic right here (Twilight's old item_key).
        // Drive the same registration path and fail closed if a guest traps or refuses.
        // `install_parts_fixture` intentionally refuses every dimension (it has no
        // engine dimension codec). The verifier is testing registration dispatch,
        // not dimension semantics, so use the same schema with a permissive shape
        // validator; the real client still runs its real validator.
        let registered = mod_api::__private::install_parts(
            &loaded.mods,
            &mod_api::__private::part_tests::rule_schema(),
            |_| true,
        );
        if let Err(errors) = registered {
            return Err(format!("package registration refused: {errors:?}"));
        }
        let stopped = loaded.stopped_modules();
        if !stopped.is_empty() {
            return Err(format!("package registration stopped modules: {stopped:?}"));
        }
        println!(
            "package registration passed for {} packages",
            loaded.mods.len()
        );
    }
    Ok(())
}

fn main() {
    let _ = log::set_logger(&LOGGER);
    log::set_max_level(log::LevelFilter::Warn);
    eprintln!("Pulley guest stack: {} MiB, thread: {} MiB",
        horizon_guest_stack::guest_bytes() >> 20, horizon_guest_stack::thread_bytes() >> 20);
    let args: Vec<_> = std::env::args().skip(1).collect();
    let result = std::thread::scope(|scope| {
        horizon_guest_stack::builder()
            .spawn_scoped(scope, || verify(&args))
            .expect("verifier guest stack")
            .join()
            .expect("verifier thread")
    });
    if let Err(error) = result {
        eprintln!("WASM verification failed: {error}");
        std::process::exit(1);
    }
}
