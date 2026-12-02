#[path = "build/catalog.rs"]
mod catalog;

use std::path::PathBuf;

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../config/switch-registry");
    println!("cargo:rerun-if-changed={}", root.display());
    let identity = catalog::read(&root).expect("checked-in switch catalog must be available");
    println!(
        "cargo:rustc-env=CMA_SWITCH_CATALOG_VERSION={}",
        identity.version
    );
    println!(
        "cargo:rustc-env=CMA_SWITCH_CATALOG_DIGEST={}",
        identity.digest
    );
}
