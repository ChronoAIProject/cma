use cma_core_store::agent_tool_open_identity::{
    tool_open_conversation, tool_open_generation, tool_open_initial, tool_open_published_row,
    tool_open_origin, tool_open_read, tool_open_restart_reply, tool_open_settlement,
    tool_open_workspace, OpenSettlement, RestartOpenReply,
};
use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus};
use vstd::prelude::*;

verus! {

fn initial_excludes_restart() {
    let initial = tool_open_initial(Some(1), AgentStatus::Ready, None);
    let later = tool_open_initial(Some(2), AgentStatus::Ready, None);
    let restarting = tool_open_initial(Some(1), AgentStatus::Restarting, None);
    let lease = tool_open_initial(Some(1), AgentStatus::Ready, Some(MajorOpKind::RestartAgent));
    assert(initial && !later && !restarting && !lease); // checks tool_open_initial_rule with agent_tool_open_identity_client::initial_excludes_restart in agent_tool_open_identity::only_initial_open_without_restart_is_eligible
}

fn requested_conversation_binds_original() {
    let original = tool_open_conversation(Some("a"), Some("a"));
    let foreign = tool_open_conversation(Some("a"), Some("b"));
    let absent = tool_open_conversation(Some("a"), None);
    let fresh = tool_open_conversation(None, Some("b"));
    assert(original && !foreign && !absent && fresh); // checks tool_open_conversation_rule with agent_tool_open_identity_client::requested_conversation_binds_original in agent_tool_open_identity::requested_resume_binds_exact_conversation
}

fn generation_is_present_and_equal() {
    let exact = tool_open_generation(Some(5), Some(5));
    let stale = tool_open_generation(Some(4), Some(5));
    let missing = tool_open_generation(None, None);
    assert(exact && !stale && !missing); // checks tool_open_generation_rule with agent_tool_open_identity_client::generation_is_present_and_equal in agent_tool_open_identity::published_runtime_requires_both_equal_generations
}

fn read_routes_by_exact_status() {
    let restarting = tool_open_read(AgentStatus::Restarting);
    let ready = tool_open_read(AgentStatus::Ready);
    let paused = tool_open_read(AgentStatus::Paused);
    let ghost expected = restarting is Pending && ready is Published && paused is Absent;
    assert(expected); // checks tool_open_read_rule with agent_tool_open_identity_client::read_routes_by_exact_status in agent_tool_open_identity::publication_read_uses_exact_original_statuses
}

fn published_read_refuses_history_sidecars() {
    let published = tool_open_published_row(AgentStatus::Ready, false, false);
    let cleanup = tool_open_published_row(AgentStatus::Ready, true, false);
    let sealed = tool_open_published_row(AgentStatus::Ready, false, true);
    let paused = tool_open_published_row(AgentStatus::Paused, false, false);
    assert(published && !cleanup && !sealed && !paused); // checks tool_open_published_row_rule with agent_tool_open_identity_client::published_read_refuses_history_sidecars in agent_tool_open_identity::published_read_refuses_either_history_field
}

fn settlement_binds_original_operation_and_generation() {
    let current = OpenSettlement { operation: Some("operation-a"), fence: Some(19), generation: Some(29) };
    let exact = tool_open_settlement(current, "operation-a", 19, 29);
    let future = tool_open_settlement(current, "operation-a", 19, 28);
    let foreign = tool_open_settlement(current, "operation-b", 19, 29);
    let stale = tool_open_settlement(current, "operation-a", 18, 29);
    let missing = tool_open_settlement(OpenSettlement { generation: None, ..current }, "operation-a", 19, 29);
    assert(exact && !future && !foreign && !stale && !missing); // checks tool_open_settlement_rule with agent_tool_open_identity_client::settlement_binds_original_operation_and_generation in agent_tool_open_identity::retained_settlement_matches_operation_fence_and_generation
}

fn workspace_requires_both_present_and_exact() {
    let exact = tool_open_workspace(Some("workspace-a"), Some("workspace-a"));
    let foreign = tool_open_workspace(Some("workspace-a"), Some("workspace-b"));
    let missing = tool_open_workspace(None, None);
    assert(exact && !foreign && !missing); // checks tool_open_workspace_rule with agent_tool_open_identity_client::workspace_requires_both_present_and_exact in agent_tool_open_identity::runtime_requires_the_exact_present_workspace
}

fn origin_is_positive_and_no_later_than_write() {
    let older = tool_open_origin(2, 3);
    let exact = tool_open_origin(3, 3);
    let later = tool_open_origin(4, 3);
    let absent = tool_open_origin(0, 3);
    assert(older && exact && !later && !absent); // checks tool_open_origin_rule with agent_tool_open_identity_client::origin_is_positive_and_no_later_than_write in agent_tool_open_identity::origin_is_positive_and_at_most_the_write_fence
}

fn restart_reply_binds_exact_reopened_identity() {
    let expected = RestartOpenReply { fence: 19, effect: "effect", agent: "agent", conversation: Some("conversation") };
    let exact = tool_open_restart_reply(expected, expected);
    let stale = tool_open_restart_reply(RestartOpenReply { fence: 18, ..expected }, expected);
    let foreign = tool_open_restart_reply(RestartOpenReply { agent: "other", ..expected }, expected);
    let moved = tool_open_restart_reply(RestartOpenReply { conversation: Some("other"), ..expected }, expected);
    let missing = tool_open_restart_reply(expected, RestartOpenReply { conversation: None, ..expected });
    assert(exact && !stale && !foreign && !moved && !missing); // checks tool_open_restart_reply_rule with agent_tool_open_identity_client::restart_reply_binds_exact_reopened_identity in agent_tool_open_identity::restart_reply_requires_exact_present_conversation_and_authority
}

}
