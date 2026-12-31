use super::agent_log_events::assert_names;
use cma_core_store::agent_log_storage::appended_event::{appended_event, rules::*};

#[test]
fn every_event_names_what_its_append_changes() {
    let named = [
        ("AgentMessage", "AgentMessage"),
        ("AgentMessageDelta", "AgentMessageDelta"),
        ("TurnCompleted", "TurnCompleted"),
    ];
    assert_names(
        |kind| format!("{:?}", appended_event(kind)),
        &named,
        "Other",
    );
    assert_names(
        |kind| carries_checkpoint(appended_event(kind)).to_string(),
        &[("AgentMessage", "false"), ("AgentMessageDelta", "false")],
        "true",
    );
    assert_names(
        |kind| enqueues_suggestions(appended_event(kind)).to_string(),
        &[("TurnCompleted", "true")],
        "false",
    );
}
