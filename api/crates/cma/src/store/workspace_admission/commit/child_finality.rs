//! Qualify historical and numbered Workspace removal victims.

use cma_operation_runner::removal::{removal_child_is_settled, ChildDeleteState};
use layer2_core::sandbox::{Agent, AgentStatus, Worktree, WorktreeStatus};

pub(super) fn qualified_child_delete(
    row: &mongodb::bson::Document,
    child: &Agent,
    worktree: Option<&Worktree>,
) -> bool {
    use mongodb::bson::Bson;

    if !removal_child_is_settled(ChildDeleteState {
        deleted: child.status == AgentStatus::Deleted,
        has_operation: child.operation_lease().is_some(),
        has_requested_stop: child.requested_stop_reason.is_some(),
        has_active_turn: child.conversation.active_turn.is_some(),
        work_settled: child.work.is_settled(),
    }) {
        return false;
    }

    // An existing numbered settlement is valid only for the same Agent and
    // Worktree incarnation. The control provider verifies the persisted
    // operation, fence and purge key, or its offline finality receipt.
    let numbered = row
        .get("op_lease")
        .is_some_and(|lease| lease != &Bson::Null)
        || row.contains_key("agent_settled_operation")
        || row.contains_key("agent_delete_finality");
    let removed_tree = worktree.is_some_and(|tree| {
        tree.status == WorktreeStatus::Removed && tree.agent_id.as_ref() == Some(&child.id)
    });
    if numbered {
        return removed_tree
            && crate::store::agent_control_lineage::has_settled_agent_delete(row, child);
    }

    // Predecessor Delete used the ordinary Agent work lease. A top-level
    // operation envelope, including a retained fence, requires numbered finality.
    removed_tree
        && child
            .deleted_at
            .as_deref()
            .and_then(layer2_core::seconds_from_rfc3339)
            .is_some()
        && row
            .get("work_pending")
            .is_none_or(|pending| pending == &Bson::Boolean(false))
}
