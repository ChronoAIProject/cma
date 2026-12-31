use cma_core_store::agent_log_storage::appended_event::rules::*;
use vstd::prelude::*;

verus! {

pub fn every_event_but_a_reply_carries_the_checkpoint() {
    let message = carries_checkpoint(AppendedEvent::AgentMessage);
    let delta = carries_checkpoint(AppendedEvent::AgentMessageDelta);
    let completed = carries_checkpoint(AppendedEvent::TurnCompleted);
    let other = carries_checkpoint(AppendedEvent::Other);
    assert(!message && !delta && completed && other); // checks appended_checkpoint_rule with appended_event_client::every_event_but_a_reply_carries_the_checkpoint in agent_log_appended_event::every_event_names_what_its_append_changes
}

pub fn only_a_completed_turn_asks_for_suggestions() {
    let message = enqueues_suggestions(AppendedEvent::AgentMessage);
    let delta = enqueues_suggestions(AppendedEvent::AgentMessageDelta);
    let completed = enqueues_suggestions(AppendedEvent::TurnCompleted);
    let other = enqueues_suggestions(AppendedEvent::Other);
    assert(!message && !delta && completed && !other); // checks appended_suggestion_rule with appended_event_client::only_a_completed_turn_asks_for_suggestions in agent_log_appended_event::every_event_names_what_its_append_changes
}

}
