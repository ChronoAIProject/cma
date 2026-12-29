use cma_kit_mongo::migration_ledger::{
    claim_allowed, completion_confirmed, exact_fence_successor, migration_index, reconcile_commit,
    validate_manifest, ClaimObservation, ClaimRefusal, ReceiptField,
};

#[test]
fn migration_selection_requires_the_exact_identifier() {
    let names = ["first-v1", "shared-v2", "shared-v2"];
    assert_eq!(migration_index(&names, "shared-v2"), Some(1));
    assert_eq!(migration_index(&names, "shared"), None);
    assert_eq!(migration_index(&names, "Shared-v2"), None);
    assert_eq!(migration_index(&[], "first-v1"), None);
}

#[test]
fn claim_rejects_unsettled_barriers_and_completed_manifests() {
    assert_eq!(
        claim_allowed(ClaimObservation::AbortBarrier { unsettled: true }),
        Err(ClaimRefusal::Unsettled)
    );
    assert_eq!(
        claim_allowed(ClaimObservation::AbortBarrier { unsettled: false }),
        Ok(())
    );
    assert_eq!(
        claim_allowed(ClaimObservation::Manifest { complete: true }),
        Err(ClaimRefusal::Completed)
    );
    assert_eq!(
        claim_allowed(ClaimObservation::Manifest { complete: false }),
        Ok(())
    );
}

#[test]
fn completion_requires_a_durable_receipt() {
    assert_eq!(completion_confirmed(false, false), Ok(false));
    assert_eq!(completion_confirmed(false, true), Ok(false));
    assert_eq!(
        completion_confirmed(true, false),
        Err("completion receipt missing")
    );
    assert_eq!(completion_confirmed(true, true), Ok(true));
}

#[test]
fn manifest_completion_requires_the_exact_receipt_shape() {
    use ReceiptField::*;
    for (header, completed, receipt, expected) in [
        (
            false,
            None,
            Missing,
            Err("migration manifest checksum or shape drift"),
        ),
        (
            false,
            Some(true),
            Present,
            Err("migration manifest checksum or shape drift"),
        ),
        (true, None, Malformed, Err("migration completion malformed")),
        (true, Some(false), Missing, Ok(false)),
        (true, Some(true), Present, Ok(true)),
        (
            true,
            Some(false),
            Present,
            Err("migration completion receipt missing or premature"),
        ),
        (
            true,
            Some(true),
            Missing,
            Err("migration completion receipt missing or premature"),
        ),
        (
            true,
            Some(true),
            Malformed,
            Err("migration completion receipt missing or premature"),
        ),
        (
            true,
            Some(false),
            Malformed,
            Err("migration completion receipt missing or premature"),
        ),
    ] {
        assert_eq!(validate_manifest(header, completed, receipt), expected);
    }
}

#[test]
fn writer_fence_requires_the_immediate_successor() {
    assert!(exact_fence_successor(0, 1));
    assert!(exact_fence_successor(i64::MAX - 1, i64::MAX));
    assert!(!exact_fence_successor(1, 1));
    assert!(!exact_fence_successor(1, 3));
    assert!(!exact_fence_successor(i64::MAX, i64::MIN));
}

#[test]
fn unknown_commit_requires_matching_readback() {
    assert_eq!(reconcile_commit(true, "unknown receipt"), Ok(()));
    assert_eq!(
        reconcile_commit(false, "unknown receipt"),
        Err("unknown receipt")
    );
}
