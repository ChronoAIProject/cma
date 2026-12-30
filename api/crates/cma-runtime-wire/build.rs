use std::fs;

#[path = "build/runtime_versions.rs"]
mod runtime_versions;

fn main() {
    println!("cargo:rerun-if-changed=runtime-versions.json");
    println!("cargo:rerun-if-changed=build/runtime_versions.rs");
    let source = fs::read_to_string("runtime-versions.json")
        .expect("runtime compatibility declaration must be readable");
    let versions =
        runtime_versions::parse(&source).expect("runtime compatibility declaration must be valid");
    println!(
        "cargo:rustc-env=CMA_RUNTIME_CONTRACT_VERSION={}",
        versions.runtime_contract
    );
    println!(
        "cargo:rustc-env=CMA_RUNTIME_BOOTSTRAP_VERSION={}",
        versions.bootstrap
    );
    println!(
        "cargo:rustc-env=CMA_RUNTIME_HOME_LAYOUT_VERSION={}",
        versions.home_layout
    );
}
