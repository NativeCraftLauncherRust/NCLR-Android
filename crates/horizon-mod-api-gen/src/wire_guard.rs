//! Release gate for the frozen NCLR wire protocol, independent of MOD_ABI.
use std::path::Path;
use sha2::{Digest, Sha256};
pub(crate) fn verify(root: &Path, generated: &str) -> Result<(), String> {
    let path = root.join("abi/nclr-wire-contract.json");
    println!("cargo:rerun-if-changed={}", path.display());
    if !path.is_file() { return Err("NCLR frozen wire contract is missing; use the complete corrected SDK".into()); }
    let lock: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let fail = || "NCLR wire contract changed: numeric IDs or codecs may be incompatible. Add and test an explicit compatibility adapter before publishing a new contract; MOD_ABI=1 alone is not proof of compatibility.".to_owned();
    let sources = lock["source_sha256"].as_object().ok_or_else(fail)?;
    for (name, expected) in sources {
        let file = root.join(name);
        println!("cargo:rerun-if-changed={}", file.display());
        let bytes = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        // Source archives and Git checkouts may normalize CRLF. The ABI is insensitive to it.
        let bytes = bytes.windows(2).enumerate().filter_map(|(i, pair)| (pair != b"\r\n").then_some(bytes[i])).chain(bytes.last().copied()).collect::<Vec<_>>();
        let actual = format!("{:x}", Sha256::digest(bytes));
        if expected.as_str() != Some(actual.as_str()) { return Err(format!("{}: {}", name, fail())); }
    }
    let actual = format!("{:x}", Sha256::digest(generated.replace("\r\n", "\n").as_bytes()));
    if lock["generated_host_sha256"].as_str() != Some(actual.as_str()) { return Err(fail()); }
    Ok(())
}
