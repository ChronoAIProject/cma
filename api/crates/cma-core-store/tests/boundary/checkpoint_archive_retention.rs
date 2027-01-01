use cma_core_store::checkpoint_objects::retention_rules::*;

fn stored<'a>(
    sandbox_id: &'a str,
    reference: &'a str,
    sha256: &'a str,
) -> CheckpointArchiveEvidence<'a> {
    CheckpointArchiveEvidence {
        id: "cpa_fixture",
        sandbox_id,
        object_reference: reference,
        sha256,
    }
}

#[test]
fn archive_belongs_to_one_sandbox_and_reference() {
    assert!(checkpoint_archive_scope_matches(
        "sbx_one", "home-a", "sbx_one", "home-a"
    ));
    assert!(!checkpoint_archive_scope_matches(
        "sbx_two", "home-a", "sbx_one", "home-a"
    ));
    assert!(!checkpoint_archive_scope_matches(
        "sbx_one", "home-b", "sbx_one", "home-a"
    ));
    assert!(!checkpoint_archive_scope_matches(
        "sbx_One", "home-a", "sbx_one", "home-a"
    ));
}

#[test]
fn only_the_exact_evicted_archive_is_retired() {
    let decide = |row| checkpoint_archive_eviction(row, "sbx_one", "home-a", "digest");
    assert!(matches!(decide(None), CheckpointArchiveEviction::Absent));
    for row in [
        stored("sbx_two", "home-a", "digest"),
        stored("sbx_one", "home-b", "digest"),
        stored("sbx_one", "home-a", "other"),
    ] {
        assert!(matches!(
            decide(Some(row)),
            CheckpointArchiveEviction::Foreign
        ));
    }
    let CheckpointArchiveEviction::Retire(change) =
        decide(Some(stored("sbx_one", "home-a", "digest")))
    else {
        panic!("the exact archive must be retired");
    };
    assert_eq!(
        (change.id, change.from, change.to),
        ("cpa_fixture", "published", "deleting")
    );
}

#[test]
fn retirement_changes_exactly_one_manifest() {
    assert!(checkpoint_archive_retired(1));
    assert!(!checkpoint_archive_retired(0));
    assert!(!checkpoint_archive_retired(2));
}
