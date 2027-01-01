//! Select the original prepared Agent receivers before live publication.

use layer2_core::{sandbox::WarmWorkspace, AgentId};

use super::prepared_connection_rules::prepare_connection_targets;
use super::prepared_readback_rules::PreparedWorktreeFrame;

pub struct PreparedConnectionTarget {
    pub agent_id: AgentId,
    pub conversation_id: String,
    pub runtime_generation: u64,
}

// formal: blocked — Traverse the actual reserved Workspace roster in its stored order and retain the confirmed receipt generation. | WarmWorkspace aggregate and legacy AgentId | prepare_connection_targets | prepared_connection::prepared_targets_keep_exact_order_and_conversation
pub fn prepared_ready_targets(
    reserved: &[WarmWorkspace],
    fallback_conversation: &str,
    runtime_generation: u64,
) -> Vec<PreparedConnectionTarget> {
    let members: Vec<_> = reserved
        .iter()
        .flat_map(|workspace| workspace.agents.iter())
        .collect();
    let conversations: Vec<_> = members
        .iter()
        .map(|member| member.conversation_id.as_deref())
        .collect();
    prepare_connection_targets(&conversations, fallback_conversation)
        .into_iter()
        .map(|(index, conversation)| PreparedConnectionTarget {
            agent_id: members[index].id.clone(),
            conversation_id: conversation.to_owned(),
            runtime_generation,
        })
        .collect()
}
/// Read the existing Worktree fields without changing their types or order.
// formal: no decision — Borrow all persisted Worktree fields for the prepared readback.
pub fn prepared_worktree_fields_of(
    worktree: &layer2_core::sandbox::Worktree,
) -> PreparedWorktreeFrame<'_> {
    PreparedWorktreeFrame {
        id: worktree.id.as_str(),
        workspace: worktree.workspace_id.as_str(),
        sandbox: worktree.sandbox_id.as_str(),
        owner: worktree.owner.as_str(),
        name: &worktree.name,
        path: &worktree.path,
        branch: &worktree.branch,
        base_commit: &worktree.base_commit,
        status: worktree.status,
        agent: worktree.agent_id.as_ref().map(|id| id.as_str()),
        revision: worktree.revision,
    }
}
