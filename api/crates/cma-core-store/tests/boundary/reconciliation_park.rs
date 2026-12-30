use cma_core_store::agent_commands::command_review::RECONCILIATION_MARKER;
use cma_core_store::agent_commands::reconciliation_park::unchecked_predecessor_park;
use mongodb::bson::doc;

#[test]
fn legacy_park_requires_the_original_unchecked_reason() {
    let reason = "stop_response_turn_changed";
    let mut command = doc! {
        "revision": 7_i64,
        RECONCILIATION_MARKER: {
            "version": 1_i32,
            "command_revision": 7_i64,
            "reason": reason,
            "parked": true,
        },
    };
    assert!(unchecked_predecessor_park(&command));

    {
        let marker = command.get_document_mut(RECONCILIATION_MARKER).unwrap();
        marker.insert("stop_response_failure_checked", true);
        marker.insert(
            "stop_response_recheck_reason",
            "stop_response_source_settled",
        );
    }
    assert!(unchecked_predecessor_park(&command));

    command
        .get_document_mut(RECONCILIATION_MARKER)
        .unwrap()
        .insert("stop_response_recheck_reason", reason);
    assert!(!unchecked_predecessor_park(&command));

    {
        let marker = command.get_document_mut(RECONCILIATION_MARKER).unwrap();
        marker.insert("parked", false);
        marker.remove("stop_response_failure_checked");
    }
    assert!(!unchecked_predecessor_park(&command));

    let marker = command.get_document_mut(RECONCILIATION_MARKER).unwrap();
    marker.insert("parked", true);
    marker.insert("command_revision", 6_i64);
    assert!(!unchecked_predecessor_park(&command));
}

#[test]
fn reconciliation_selection_keeps_reason_priority_across_both_fields() {
    use cma_core_store::agent_commands::reconciliation_park::stop_response_recheck;

    for (current, retained, result) in [
        (
            "stop_response_turn_changed",
            "stop_response_runtime_replaced",
            Some("stop_response_runtime_replaced"),
        ),
        (
            "stop_response_source_settled",
            "stop_response_turn_changed",
            Some("stop_response_turn_changed"),
        ),
        (
            "invalid_evidence",
            "stop_response_source_settled",
            Some("stop_response_source_settled"),
        ),
        ("invalid_evidence", "missing_evidence", None),
    ] {
        let command = doc! {
            "revision": 7_i64,
            RECONCILIATION_MARKER: {
                "version": 1_i32,
                "command_revision": 7_i64,
                "reason": current,
                "stop_response_recheck_reason": retained,
            },
        };
        assert_eq!(
            stop_response_recheck(&command).map(|reason| reason.code()),
            result
        );
    }
}

#[test]
fn stored_park_disposition_keeps_current_marker_and_typed_retry() {
    use cma_core_store::agent_commands::reconciliation_park::{blocked, parked, requires_review};
    use mongodb::bson::{Bson, DateTime};

    for (revision, permanent, reason, expiry, expect_blocked, expect_parked, expect_review) in [
        (
            7,
            true,
            "invalid_evidence",
            Bson::DateTime(DateTime::from_millis(i64::MIN)),
            true,
            true,
            true,
        ),
        (7, true, "missing_evidence", Bson::Null, true, true, false),
        (
            7,
            false,
            "invalid_evidence",
            Bson::DateTime(DateTime::from_millis(i64::MAX)),
            true,
            false,
            false,
        ),
        (
            7,
            false,
            "invalid_evidence",
            Bson::DateTime(DateTime::from_millis(i64::MIN)),
            false,
            false,
            false,
        ),
        (
            7,
            false,
            "invalid_evidence",
            Bson::Int64(i64::MAX),
            false,
            false,
            false,
        ),
        (
            6,
            true,
            "invalid_evidence",
            Bson::DateTime(DateTime::from_millis(i64::MAX)),
            false,
            false,
            false,
        ),
    ] {
        let row = doc! {
            "revision": 7_i64,
            RECONCILIATION_MARKER: {
                "version": 1_i32,
                "command_revision": revision as i64,
                "parked": permanent,
                "reason": reason,
                "retry_after": expiry,
            },
        };
        assert_eq!(
            (blocked(&row), parked(&row), requires_review(&row)),
            (expect_blocked, expect_parked, expect_review)
        );
    }
}

#[test]
fn marker_keeps_exact_bson_revision_and_dispatch() {
    use cma_core_store::agent_commands::reconciliation_park::parked;
    use mongodb::bson::Bson;

    let mut row = doc! {
        "revision": 7_i64,
        "record": { "work": { "dispatch": { "operation_sequence": 3_i64 } } },
        RECONCILIATION_MARKER: {
            "version": 1_i32,
            "command_revision": 7_i64,
            "operation_sequence": 3_i64,
            "parked": true,
        },
    };
    assert!(parked(&row));
    for version in [Bson::Int64(1), Bson::Int32(2), Bson::Null] {
        let mut copy = row.clone();
        copy.get_document_mut(RECONCILIATION_MARKER)
            .unwrap()
            .insert("version", version);
        assert!(!parked(&copy));
    }
    let marker = row.get_document_mut(RECONCILIATION_MARKER).unwrap();
    marker.insert("operation_sequence", 3_i32);
    assert!(!parked(&row));
    row.remove("record");
    assert!(!parked(&row));
    let marker = row.get_document_mut(RECONCILIATION_MARKER).unwrap();
    marker.remove("operation_sequence");
    marker.insert("command_revision", Bson::Null);
    assert!(!parked(&row));
    row.remove("revision");
    assert!(parked(&row));
    row.get_document_mut(RECONCILIATION_MARKER)
        .unwrap()
        .remove("command_revision");
    assert!(!parked(&row));
}
