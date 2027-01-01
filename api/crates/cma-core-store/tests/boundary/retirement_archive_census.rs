use cma_core_store::retirement_archive::{
    census_rules::collection_census_matches, compatible_historical_record, validate_census,
    DatabaseRecord, Manifest, REFUSED,
};
use layer3_adapter::permanent_custody::{digest, CustodyPolicy, ObjectReceipt};

fn object() -> ObjectReceipt {
    ObjectReceipt {
        key: "fixture".into(),
        generation: "1".into(),
        sha256: digest(&[]),
        bytes: 0,
    }
}

pub(super) fn row(name: &str) -> DatabaseRecord {
    DatabaseRecord {
        collection: name.into(),
        documents: 0,
        bytes: 0,
        sha256: digest(&[]),
        objects: vec![],
    }
}

pub(super) fn manifest(names: &[&str]) -> Manifest {
    Manifest {
        format: 1,
        operation_id: "operation".into(),
        request_sha256: digest(b"request"),
        original_request: object(),
        original_source: object(),
        exclusion: object(),
        custody: CustodyPolicy {
            format: 1,
            bucket: "fixture".into(),
            metageneration: "1".into(),
            permanent_hold: true,
            private_uniform_access: true,
            independent_read_only: true,
        },
        schema_sha256: digest(b"schema"),
        external_objects: vec![],
        files: vec![],
        database: names.iter().map(|name| row(name)).collect(),
    }
}

#[test]
fn archive_census_preserves_collection_membership() {
    let expected = ["sandboxes", "agents"];
    assert_eq!(
        validate_census(&manifest(&["agents", "sandboxes"]), &expected),
        Ok(())
    );
    for observed in [
        vec!["agents"],
        vec!["agents", "agents"],
        vec!["agents", "worktrees"],
        vec!["agents", "sandboxes", "worktrees"],
    ] {
        assert_eq!(
            validate_census(&manifest(&observed), &expected),
            Err(REFUSED)
        );
    }
    assert!(collection_census_matches(&[], &[]));
    // The original schema caller supplies a unique expected census. Retain
    // the public helper's historical length-and-containment semantics as well.
    assert!(collection_census_matches(
        &["sandboxes", "agents"],
        &["agents", "agents"]
    ));
    assert!(!collection_census_matches(
        &["agents", "agents"],
        &["agents", "agents"]
    ));
}

#[test]
fn new_archive_namespace_requires_the_canonical_empty_record() {
    let old = ["sandboxes"];
    let mut extra = row("worktrees");
    assert!(compatible_historical_record(&old, &extra));
    extra.documents = 1;
    assert!(!compatible_historical_record(&old, &extra));
    extra.documents = 0;
    extra.bytes = 1;
    assert!(!compatible_historical_record(&old, &extra));
    extra.bytes = 0;
    extra.sha256 = digest(b"nonempty");
    assert!(!compatible_historical_record(&old, &extra));
    extra.sha256 = digest(&[]);
    extra.objects.push(object());
    assert!(!compatible_historical_record(&old, &extra));
    extra.collection = "sandboxes".into();
    extra.documents = 7;
    assert!(compatible_historical_record(&old, &extra));
}
