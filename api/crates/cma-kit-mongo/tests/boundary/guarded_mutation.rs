use cma_kit_mongo::guarded_mutation_rules::*;
use cma_kit_mongo::guarded_write_rules::LifecycleFenceRead;

#[test]
fn checks_bson_shape_before_update_operator() {
    assert_eq!(
        lifecycle_update_operator(b"set", false),
        LifecycleUpdateOperator::InvalidDocument
    );
    assert_eq!(
        lifecycle_update_operator(b"set", true),
        LifecycleUpdateOperator::InvalidOperator
    );
    assert_eq!(
        lifecycle_update_operator(b"", true),
        LifecycleUpdateOperator::InvalidOperator
    );
    assert_eq!(
        lifecycle_update_operator(b"$set", true),
        LifecycleUpdateOperator::ReadFields
    );
}

#[test]
fn matches_exact_and_nested_paths_at_a_dot() {
    assert!(lifecycle_path_contains(b"op_lease", b"op_lease"));
    assert!(lifecycle_path_contains(b"op_lease", b"op_lease.op_fence"));
    assert!(!lifecycle_path_contains(b"op_lease", b"op_lease_other"));
    assert!(!lifecycle_path_contains(b"op_lease.op_fence", b"op_lease"));
}

#[test]
fn protects_paths_and_only_uses_rename_destinations() {
    let protected: &[&[u8]] = &[b"sequence", b"op_lease.op_fence"];
    assert!(lifecycle_mutation_touches(
        "$set",
        b"op_lease",
        None,
        protected
    ));
    assert!(lifecycle_mutation_touches(
        "$rename",
        b"other",
        Some(b"op_lease"),
        protected
    ));
    assert!(!lifecycle_mutation_touches(
        "$set",
        b"other",
        Some(b"op_lease"),
        protected
    ));
    assert!(!lifecycle_mutation_touches(
        "$rename",
        b"unrelated",
        Some(b"op_lease_other"),
        protected
    ));
    assert!(lifecycle_mutation_touches(
        "$rename",
        b"op_lease",
        None,
        protected
    ));
}

#[test]
fn reads_authority_only_after_an_unmatched_write() {
    use LifecycleFenceRead::{Current, Stale, Superseded};
    use LifecycleWriteObservation::{Fence, Matched};
    assert_eq!(
        lifecycle_guarded_reply(Matched(1)),
        LifecycleWriteReply::Applied
    );
    assert_eq!(
        lifecycle_guarded_reply(Matched(0)),
        LifecycleWriteReply::ReadFence
    );
    assert_eq!(
        lifecycle_guarded_reply(Fence(Stale)),
        LifecycleWriteReply::Stale
    );
    assert_eq!(
        lifecycle_guarded_reply(Fence(Current)),
        LifecycleWriteReply::Superseded
    );
    assert_eq!(
        lifecycle_guarded_reply(Fence(Superseded)),
        LifecycleWriteReply::Superseded
    );
}

#[test]
fn refuses_absent_and_terminal_preemption_sources() {
    let terminal = ["retired", "deleted", "removed"];
    assert!(!lifecycle_preemption_source(None, terminal));
    for status in terminal {
        assert!(!lifecycle_preemption_source(Some(Some(status)), terminal));
    }
    assert!(lifecycle_preemption_source(Some(None), terminal));
    assert!(lifecycle_preemption_source(
        Some(Some("removing")),
        terminal
    ));
}

#[test]
fn distinguishes_vacant_malformed_and_negative_fences() {
    use LifecycleLeaseObservation::*;
    assert_eq!(lifecycle_stored_fence(Vacant), Ok(None));
    assert_eq!(
        lifecycle_stored_fence(InvalidEnvelope),
        Err(LifecycleFenceInvalid::Envelope)
    );
    assert_eq!(
        lifecycle_stored_fence(Document(None)),
        Err(LifecycleFenceInvalid::Field)
    );
    assert_eq!(
        lifecycle_stored_fence(Document(Some(-1))),
        Err(LifecycleFenceInvalid::Negative)
    );
    assert_eq!(lifecycle_stored_fence(Document(Some(0))), Ok(Some(0)));
}
