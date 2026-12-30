use cma_core_store::command_records::{
    capacity_sidecar_matches, claimable_status_filter, dispatched_status_filter,
    interruption_matches, normalized_status, queued_input_marker_matches, set_status,
    work_scan_status_filter,
};
use layer2_core::sandbox::agent_io::CommandLedgerError;
use mongodb::bson::{doc, Bson};

#[test]
fn command_status_preserves_the_legacy_wire_spelling_and_filters() {
    for (stored, normalized) in [
        ("admitted", "queued"),
        ("pending_startup", "queued"),
        ("running", "in_progress"),
        ("interrupted", "cancelled"),
        ("waiting_action", "waiting_action"),
    ] {
        let mut document = doc! {"status":"old","record":{"status":"old"}};
        set_status(&mut document, stored).unwrap();
        let nested = document.get_document("record").unwrap();
        assert_eq!(
            normalized_status(document.get_str("status").unwrap(), nested).unwrap(),
            normalized
        );
        assert!(matches!(
            normalized_status(stored, &doc! {"status":"different"}),
            Err(CommandLedgerError::Corrupt)
        ));
    }
    assert_eq!(
        claimable_status_filter(),
        doc! {"$in":["queued","waiting_action"]}
    );
    assert_eq!(
        dispatched_status_filter(),
        doc! {"$in":["running","in_progress","waiting_action"]}
    );
    assert_eq!(
        work_scan_status_filter(),
        doc! {"$in":["queued","running","in_progress","waiting_action"]}
    );
}

#[test]
fn interrupted_command_requires_a_valid_fence_time_and_original_cursor() {
    let row = doc! {"op_fence": 1_i64, "event_cursor": 9_i64, "at": "2026-11-01T00:00:00Z"};
    assert!(interruption_matches(&row, 9, false));
    assert!(!interruption_matches(&row, 10, false));
    assert!(!interruption_matches(&row, 9, true));
    for (field, value) in [
        ("op_fence", Bson::Int64(0)),
        ("event_cursor", Bson::Int64(-1)),
        ("at", Bson::String("invalid".into())),
    ] {
        let mut corrupt = row.clone();
        corrupt.insert(field, value);
        assert!(!interruption_matches(&corrupt, 9, false));
    }
}

#[test]
fn queued_input_marker_uses_a_strict_int32_until_dispatch_or_finality() {
    assert!(queued_input_marker_matches(
        Some(&Bson::Int32(1)),
        true,
        false,
        false
    ));
    assert!(!queued_input_marker_matches(
        Some(&Bson::Int64(1)),
        true,
        false,
        false
    ));
    assert!(!queued_input_marker_matches(None, true, false, false));
    for (has_input, terminal, dispatched) in [
        (false, false, false),
        (true, true, false),
        (true, false, true),
    ] {
        assert!(queued_input_marker_matches(
            None, has_input, terminal, dispatched
        ));
        assert!(!queued_input_marker_matches(
            Some(&Bson::Int32(1)),
            has_input,
            terminal,
            dispatched
        ));
    }
}

#[test]
fn capacity_sidecar_requires_exact_tag_and_a_legacy_undispatched_failure() {
    let tag = Bson::String("session_capacity_unavailable".into());
    assert!(capacity_sidecar_matches(&tag, true, false, true));
    assert!(!capacity_sidecar_matches(&tag, false, false, true));
    assert!(!capacity_sidecar_matches(&tag, true, true, true));
    assert!(!capacity_sidecar_matches(&tag, true, false, false));
    assert!(!capacity_sidecar_matches(&Bson::Null, true, false, true));
}
