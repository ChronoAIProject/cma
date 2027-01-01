use cma_core_store::creation_expiry::rules::*;

const ID: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const GENERATION: &str = "11111111111111111111111111111111";

#[test]
fn failed_linked_scan_keeps_index_and_cursor() {
    assert!(failed_linked_scan(false, "epoch", Some("previous")).is_none());
    let plan = failed_linked_scan(true, "epoch", Some("previous")).unwrap();
    assert_eq!(plan.epoch, "epoch");
    assert_eq!(plan.after, Some("previous"));
    assert_eq!(plan.after_operator, "$gt");
    assert_eq!(plan.id_format, "^[0-9a-f]{32}$");
    assert_eq!(plan.status, "failed");
    assert_eq!(plan.hint, "creation_terminal_recovery");
    assert_eq!(plan.projection, ["_id", "owner", "creation_fence"]);
    assert_eq!(plan.sort, "_id");
    assert_eq!(plan.limit, 32);
}

#[test]
fn expired_scan_uses_the_database_clock_inclusively() {
    assert!(expired_unlinked_scan(false, "deploy", "epoch").is_none());
    let plan = expired_unlinked_scan(true, "deploy", "epoch").unwrap();
    assert_eq!((plan.deployment, plan.epoch), ("deploy", "epoch"));
    assert_eq!(plan.id_format, "^[0-9a-f]{64}$");
    assert_eq!(plan.generation_format, "^[0-9a-f]{32}$");
    assert_eq!(plan.state, "pending");
    assert_eq!(plan.operations, ["sandbox", "agent_bootstrap"]);
    assert_eq!(plan.deadline, ("$lte", "$lease_until", "$$NOW"));
    assert_eq!(plan.projection, ["_id", "owner", "identity", "generation"]);
    assert_eq!(plan.sort, ["lease_until", "_id"]);
    assert_eq!(plan.limit, 32);
}

#[test]
fn expiry_coordinates_require_exact_widths() {
    assert!(creation_expiry_coordinates(
        "owner",
        ID.as_bytes(),
        GENERATION.as_bytes()
    ));
    assert!(!creation_expiry_coordinates(
        "",
        ID.as_bytes(),
        GENERATION.as_bytes()
    ));
    assert!(!creation_expiry_coordinates(
        "owner",
        ID.as_bytes(),
        &GENERATION.as_bytes()[1..]
    ));
    assert!(!creation_expiry_coordinates(
        "owner",
        ID.as_bytes(),
        b"1111111111111111111111111111111A"
    ));
}

#[test]
fn linked_failure_requires_the_live_epoch() {
    assert!(failed_creation_evidence(
        "owner",
        ID.as_bytes(),
        GENERATION.as_bytes(),
        "now",
        "now"
    ));
    assert!(!failed_creation_evidence(
        "owner",
        ID.as_bytes(),
        GENERATION.as_bytes(),
        "now",
        "old"
    ));
}

#[test]
fn expired_cas_preserves_the_scan_identity() {
    let row = expired_creation_identity(Some("record"), Some("owner"), Some(ID), Some(GENERATION))
        .unwrap();
    assert_eq!(
        (row.id, row.owner, row.identity, row.generation),
        ("record", "owner", ID, GENERATION)
    );
    assert!(expired_creation_identity(None, Some("owner"), Some(ID), Some(GENERATION)).is_none());
    assert!(expired_creation_identity(Some("record"), Some("owner"), Some(ID), None).is_none());
}

#[test]
fn full_pages_keep_the_continuation() {
    assert!(failed_creation_scan_complete(0));
    assert!(failed_creation_scan_complete(31));
    assert!(!failed_creation_scan_complete(32));
}

#[test]
fn only_one_match_reports_settlement() {
    assert!(!expired_creation_settled(0));
    assert!(expired_creation_settled(1));
    assert!(!expired_creation_settled(2));
}
