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
