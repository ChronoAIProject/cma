use cma_core_store::sandbox_storage::unpublished_recovery_admission::rules::{
    recovery_evidence, recovery_parent,
};

#[test]
fn a_recovery_needs_every_piece_of_evidence() {
    let found = recovery_evidence(Some("runtime"), Some("claim"), Some(u64::MAX)).unwrap();
    assert_eq!(
        (found.runtime, found.claim, found.generation),
        ("runtime", "claim", u64::MAX)
    );
    assert!(recovery_evidence(None::<&str>, Some("claim"), Some(1)).is_none());
    assert!(recovery_evidence(Some("runtime"), None::<&str>, Some(1)).is_none());
    assert!(recovery_evidence(Some("runtime"), Some("claim"), None).is_none());
}

#[test]
fn the_admission_write_names_the_exact_parent() {
    let parent = recovery_parent("sbx_1", "failed", Some("lease"), 7, 41, 900);
    assert_eq!((parent.id, parent.status), ("sbx_1", "failed"));
    assert_eq!(parent.predecessor, Some("lease"));
    assert_eq!((parent.revision, parent.last_seq), (7, 41));
    assert_eq!(parent.before_ms, 900);
}

#[test]
fn only_a_shard_owner_permits_the_recovery_clock() {
    use cma_core_store::sandbox_storage::unpublished_recovery_admission::rules::recovery_clock_source;
    assert_eq!(
        recovery_clock_source(17, Some("owner")),
        Some((17, "owner"))
    );
    assert_eq!(recovery_clock_source(17, None::<&str>), None);
}
