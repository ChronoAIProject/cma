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
