//! Qualify historical and numbered Workspace removal victims.

use cma_operation_runner::removal::{removal_child_is_settled, ChildDeleteState};
use layer2_core::sandbox::{Agent, AgentStatus, Worktree, WorktreeStatus};
use mongodb::bson::{Bson, Document};

pub mod rules;
use rules::{child_delete_path, historical_child_delete, ChildDeletePath, ChildWorktree};

// formal: core — Qualify the settled Agent and its removed Worktree using the retained Delete format. | Agent aggregate, BSON and timestamp decoder | Project the original state and field presence, then call the numbered finality reader on the same row and Agent only for numbered evidence. Also decided by cma_operation_runner::removal::removal_child_is_settled, workspace_removal_child_finality::rules::historical_child_delete. | workspace_removal_child_finality::rules::child_delete_path
pub fn qualified_child_delete(
    row: &Document,
    child: &Agent,
    worktree: Option<&Worktree>,
    has_settled_agent_delete: fn(&Document, &Agent) -> bool,
) -> bool {
    if !removal_child_is_settled(ChildDeleteState {
        deleted: child.status == AgentStatus::Deleted,
        has_operation: child.operation_lease().is_some(),
        has_requested_stop: child.requested_stop_reason.is_some(),
        has_active_turn: child.conversation.active_turn.is_some(),
        work_settled: child.work.is_settled(),
    }) {
        return false;
    }

    // A retained operation fence or finality marker requires the numbered
    // reader, even when the historical Delete fields would otherwise qualify.
    match child_delete_path(
        child.id.as_str(),
        worktree.map(|tree| ChildWorktree {
            removed: tree.status == WorktreeStatus::Removed,
            agent: tree.agent_id.as_ref().map(|id| id.as_str()),
        }),
        row.get("op_lease").map(|lease| matches!(lease, Bson::Null)),
        row.contains_key("agent_settled_operation"),
        row.contains_key("agent_delete_finality"),
    ) {
        ChildDeletePath::Refuse => false,
        ChildDeletePath::Numbered => has_settled_agent_delete(row, child),
        ChildDeletePath::Historical => historical_child_delete(
            child
                .deleted_at
                .as_deref()
                .and_then(layer2_core::seconds_from_rfc3339),
            row.get("work_pending").map(Bson::as_bool),
        ),
    }
}
