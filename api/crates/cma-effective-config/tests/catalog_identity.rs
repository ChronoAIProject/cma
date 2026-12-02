#[path = "../build/catalog.rs"]
mod catalog;

use cma_effective_config::readback::catalog::{version, DIGEST};
use std::{fs, path::PathBuf};

#[test]
fn compiled_identity_matches_the_complete_source_catalog() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../config/switch-registry");
    let source = catalog::read(&root).unwrap();
    assert_eq!(source.version, version());
    assert_eq!(source.digest, DIGEST);
}

#[test]
fn metadata_and_membership_change_identity_but_json_formatting_does_not() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(uuid::Uuid::new_v4().to_string());
    fs::create_dir_all(root.join("entries")).unwrap();
    let index = root.join("index.json");
    fs::write(
        &index,
        r#"{"schema_version":1,"registry_version":7,"entries":"entries"}"#,
    )
    .unwrap();
    fs::write(root.join("schema.json"), "{}").unwrap();
    let shard = root.join("entries/example.json");
    fs::write(
        &shard,
        r#"{"entries":[{"owner_role":"application","lifecycle":"startup"}]}"#,
    )
    .unwrap();
    let first = catalog::read(&root).unwrap();
    assert_eq!(first.version, 7);
    fs::write(
        &shard,
        r#"{ "entries": [ {"lifecycle":"startup", "owner_role":"application"} ] }"#,
    )
    .unwrap();
    assert_eq!(catalog::read(&root).unwrap().digest, first.digest);
    fs::write(
        &shard,
        r#"{"entries":[{"owner_role":"application","lifecycle":"release"}]}"#,
    )
    .unwrap();
    assert_ne!(catalog::read(&root).unwrap().digest, first.digest);
    fs::write(root.join("entries/extra.json"), r#"{"entries":[]}"#).unwrap();
    let extra = catalog::read(&root).unwrap();
    fs::remove_file(&shard).unwrap();
    assert_ne!(catalog::read(&root).unwrap().digest, extra.digest);
    fs::remove_file(index).unwrap();
    assert!(catalog::read(&root).is_err());
    fs::remove_dir_all(root).unwrap();
}
