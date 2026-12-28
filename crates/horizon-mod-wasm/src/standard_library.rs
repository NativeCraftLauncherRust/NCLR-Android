//! Standard-library discovery shared by the installed loader and release verifier.
use crate::{Loaded, Refusal, WasmPackage, module_cache};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub struct Member {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
    pub sha256: String,
}

#[derive(Default)]
pub struct Inventory {
    pub members: Vec<Member>,
    pub diagnostics: Vec<String>,
}

impl Inventory {
    /// Always inspect both the directory and the legacy sibling file.
    pub fn read(directory: &Path, legacy: &Path) -> Self {
        let mut inventory = Self::default();
        let mut paths = Vec::new();
        inventory.diagnostics.push(format!(
            "search {} and {}",
            directory.display(),
            legacy.display()
        ));
        match std::fs::read_dir(directory) {
            Ok(entries) => {
                for entry in entries {
                    match entry {
                        Ok(entry) if entry.path().extension().is_some_and(|ext| ext == "wasm") => {
                            paths.push(entry.path())
                        }
                        Ok(_) => {}
                        Err(error) => inventory
                            .diagnostics
                            .push(format!("read directory {}: {error}", directory.display())),
                    }
                }
            }
            Err(error) => inventory
                .diagnostics
                .push(format!("read directory {}: {error}", directory.display())),
        }
        paths.sort();
        paths.push(legacy.to_owned());
        let manifest_path = directory.join("manifest.json");
        let manifest = match std::fs::read(&manifest_path) {
            Ok(bytes) => match serde_json::from_slice::<serde_json::Value>(&bytes) {
                Ok(value) => Some(value),
                Err(error) => {
                    inventory.diagnostics.push(format!(
                        "invalid manifest {}: {error}",
                        manifest_path.display()
                    ));
                    None
                }
            },
            Err(error) => {
                inventory.diagnostics.push(format!(
                    "read manifest {}: {error}",
                    manifest_path.display()
                ));
                None
            }
        };
        let mut hashes = BTreeSet::new();
        for path in paths {
            let bytes = match std::fs::read(&path) {
                Ok(bytes) => bytes,
                Err(error) => {
                    inventory
                        .diagnostics
                        .push(format!("read {}: {error}", path.display()));
                    continue;
                }
            };
            let sha256 = format!("{:x}", Sha256::digest(&bytes));
            if path != legacy {
                let expected = manifest
                    .as_ref()
                    .and_then(|value| value["members"].as_array())
                    .and_then(|members| {
                        members.iter().find(|member| {
                            path.file_name().and_then(|name| name.to_str())
                                == member["file"].as_str()
                        })
                    })
                    .and_then(|member| member["sha256"].as_str());
                if let Some(expected) = expected
                    && expected != sha256
                {
                    inventory.diagnostics.push(format!(
                        "SHA-256 mismatch {}: expected {expected}, got {sha256}",
                        path.display()
                    ));
                    continue;
                }
            }
            if let Err(error) = wasmparser::Validator::new().validate_all(&bytes) {
                inventory
                    .diagnostics
                    .push(format!("invalid wasm {}: {error}", path.display()));
                continue;
            }
            if !hashes.insert(sha256.clone()) {
                inventory
                    .diagnostics
                    .push(format!("duplicate {} sha256={sha256}", path.display()));
                continue;
            }
            inventory
                .diagnostics
                .push(format!("candidate {} sha256={sha256}", path.display()));
            inventory.members.push(Member {
                path,
                bytes,
                sha256,
            });
        }
        inventory
    }

    pub(crate) fn installed() -> Self {
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(error) => {
                return Self {
                    diagnostics: vec![format!("current executable path: {error}")],
                    ..Self::default()
                };
            }
        };
        let directory = std::env::var_os("HORIZON_WASM_STD_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| exe.with_file_name("horizon-wasm-std"));
        let legacy = exe.with_file_name("horizon-wasm-std.wasm");
        Self::read(&directory, &legacy)
    }

    pub(crate) fn load(
        &mut self,
        packages: Vec<WasmPackage>,
        cache: Option<&module_cache::ModuleCache>,
        memory_cap_mib: u32,
        call_budget_ms: u64,
        side: horizon_mod_package::manifest::Side,
    ) -> Loaded {
        if self.members.is_empty() {
            let why = Refusal::Runtime(format!(
                "wasm standard library unavailable | {}",
                self.diagnostics.join(" | ")
            ));
            return Loaded {
                refused: packages
                    .into_iter()
                    .map(|package| (package.manifest.id, why.clone()))
                    .collect(),
                ..Loaded::default()
            };
        }
        let members: Vec<_> = self
            .members
            .iter()
            .map(|member| member.bytes.as_slice())
            .collect();
        let names: Vec<_> = self
            .members
            .iter()
            .map(|member| format!("{} sha256={}", member.path.display(), member.sha256))
            .collect();
        crate::load_with_cache_multi(
            &members,
            &names,
            packages,
            cache,
            memory_cap_mib,
            call_budget_ms,
            side,
            &mut self.diagnostics,
        )
    }

    /// Uses the production dependency grouping, linker and API subscription checks.
    pub fn load_packages(&mut self, packages: Vec<WasmPackage>) -> Loaded {
        self.load(
            packages,
            None,
            horizon_mod_package::manifest::MAX_WASM_MEMORY_MIB,
            0,
            horizon_mod_package::manifest::Side::Both,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_legacy_after_directory_and_deduplicates_bytes() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("horizon-wasm-std");
        let legacy = root.path().join("horizon-wasm-std.wasm");
        std::fs::create_dir(&directory).unwrap();
        std::fs::write(directory.join("a.wasm"), b"corrupt").unwrap();
        std::fs::write(directory.join("b.wasm"), b"\0asm\x01\0\0\0").unwrap();
        std::fs::write(&legacy, b"\0asm\x01\0\0\0").unwrap();
        let inventory = Inventory::read(&directory, &legacy);
        assert_eq!(inventory.members.len(), 1);
        assert!(
            inventory
                .diagnostics
                .iter()
                .any(|line| line.contains("invalid wasm"))
        );
        assert!(
            inventory
                .diagnostics
                .iter()
                .any(|line| line.contains("duplicate"))
        );
        std::fs::remove_dir_all(&directory).unwrap();
        assert_eq!(Inventory::read(&directory, &legacy).members.len(), 1);
        std::fs::remove_file(&legacy).unwrap();
        let inventory = Inventory::read(&directory, &legacy);
        assert!(inventory.members.is_empty());
        assert!(
            inventory
                .diagnostics
                .iter()
                .any(|line| line.contains("read directory"))
        );
    }
}

