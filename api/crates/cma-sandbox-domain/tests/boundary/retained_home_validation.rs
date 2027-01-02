use cma_sandbox_domain::bootstrap_inputs::home_attachment_receipt;
use cma_sandbox_domain::retained_home_validation::*;

const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[test]
fn attachment_selection_keeps_only_successful_unreleased_evidence() {
    assert_eq!(home_attachment_receipt(false, Some("receipt")), Some("receipt"));
    assert_eq!(home_attachment_receipt(true, Some("receipt")), None);
    assert_eq!(home_attachment_receipt(false, None::<&str>), None);
    assert_eq!(
        attachment_evidence(Ok::<_, &str>("identity")),
        Some("identity")
    );
    assert_eq!(attachment_evidence(Err::<&str, _>("failed read")), None);
}

#[test]
fn restore_guards_use_original_identifiers_generations_and_time() {
    let at_bound = "é".repeat(256);
    assert!(restore_identifier(&at_bound));
    for rejected in [
        "",
        " id",
        "id\u{2002}",
        "a\u{7f}b",
        "a\u{85}b",
        &format!("{at_bound}a"),
    ] {
        assert!(!restore_identifier(rejected), "{rejected:?}");
    }
    assert!(restore_record_valid(
        "restore",
        "backup",
        "op",
        "owner",
        DIGEST,
        Some(0),
        Some(1),
        None,
        None
    ));
    assert!(!restore_record_valid(
        "restore",
        "backup",
        "op",
        "owner",
        DIGEST,
        Some(0),
        Some(1),
        Some(""),
        None
    ));
    assert!(!restore_record_valid(
        "restore",
        "backup",
        "op",
        "owner",
        DIGEST,
        Some(0),
        Some(1),
        None,
        Some("")
    ));
    assert!(restore_receipt_header(DIGEST, "home", 1, Some(0), Some(0)));
    assert!(!restore_receipt_header(DIGEST, "home", 0, Some(0), Some(0)));
    assert!(!restore_receipt_header(DIGEST, "home", 1, None, Some(0)));
    assert!(!restore_receipt_header(DIGEST, "home", 1, Some(0), None));
}

#[test]
fn restore_rosters_refuse_duplicate_and_overlapping_identities() {
    assert!(restore_roster_valid(&[]));
    assert!(restore_roster_valid(&["b", "a"]));
    assert!(!restore_roster_valid(&["b", "a", "b"]));
    assert!(!restore_roster_valid(&["b", " a"]));
    assert!(restore_coverage_disjoint(&["b", "a"], &["c"]));
    assert!(!restore_coverage_disjoint(&["b", "a"], &["c", "a"]));
}

#[test]
fn superseded_homes_keep_identity_storage_and_history() {
    assert!(superseded_home_header("restore", 2, 2, Some(0)));
    assert!(!superseded_home_header("restore", 0, 2, Some(0)));
    assert!(!superseded_home_header("restore", 3, 2, Some(0)));

    let old = (Some("scope"), "disk", "version");
    assert!(superseded_home_authority(
        "identity",
        "identity",
        old,
        None,
        &["earlier"]
    ));
    assert!(!superseded_home_authority(
        "identity",
        "other",
        old,
        None,
        &[]
    ));
    assert!(!superseded_home_authority(
        "identity",
        "identity",
        old,
        Some(old),
        &[]
    ));
    assert!(superseded_home_authority(
        "identity",
        "identity",
        old,
        Some((None, "disk", "version")),
        &[]
    ));
    assert!(!superseded_home_authority(
        "identity",
        "identity",
        old,
        None,
        &["earlier", "identity"]
    ));
}
