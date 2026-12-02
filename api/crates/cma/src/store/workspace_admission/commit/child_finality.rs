//! Qualify historical and numbered Workspace removal victims.

use layer2_core::sandbox::{Agent, Worktree, WorktreeStatus};

pub(super) fn qualified_child_delete(
    row: &mongodb::bson::Document,
    child: &Agent,
    worktree: Option<&Worktree>,
) -> bool {
    use mongodb::bson::Bson;

    // An existing numbered settlement is valid only for the same Agent and
    // Worktree incarnation. The control provider verifies the persisted
    // operation, fence and purge key, or its offline finality receipt.
    let numbered = match row.get("op_lease") {
        None | Some(Bson::Null) => false,
        Some(Bson::Document(lease)) if lease.len() == 1 => match lease.get("op_fence") {
            Some(Bson::Int32(fence)) => *fence <= 0,
            Some(Bson::Int64(fence)) => *fence <= 0,
            _ => true,
        },
        Some(_) => true,
    } || row.contains_key("agent_settled_operation")
        || row.contains_key("agent_delete_finality");
    let removed_tree = worktree.is_some_and(|tree| {
        tree.status == WorktreeStatus::Removed && tree.agent_id.as_ref() == Some(&child.id)
    });
    if numbered {
        return removed_tree
            && crate::store::agent_control_lineage::has_settled_agent_delete(row, child);
    }

    // Historical terminal rows carry no active operation or settlement
    // marker. Retain only settled, timestamped historical deletions.
    (worktree.is_none() || removed_tree)
        && child
            .deleted_at
            .as_deref()
            .and_then(layer2_core::seconds_from_rfc3339)
            .is_some()
        && child.operation_lease().is_none()
        && child.requested_stop_reason.is_none()
        && child.conversation.active_turn.is_none()
        && child.work.is_settled()
        && row
            .get("work_pending")
            .is_none_or(|pending| pending == &Bson::Boolean(false))
}
