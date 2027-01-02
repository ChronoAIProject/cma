//! Qualify historical and numbered Workspace removal victims.

use cma_operation_runner::removal::{removal_child_is_settled, ChildDeleteState};
use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, AgentStatus, Worktree, WorktreeStatus,
};
use mongodb::bson::{Bson, Document};

pub mod rules;
use rules::{
    child_delete_path, child_evidence, historical_child_delete, qualified_child_delete_path,
    ChildDeletePath, ChildWorktree,
};

// formal: core — Qualify the settled Agent and its removed Worktree using the retained Delete format. | Agent aggregate, BSON and timestamp decoder | cma_operation_runner::removal::removal_child_is_settled admits the Agent first. Numbered evidence then goes to the supplied finality reader and historical evidence to historical_child_delete, on the same row and Agent. | workspace_removal_child_finality::rules::child_delete_path
pub fn qualified_child_delete(
    row: &Document,
    child: &Agent,
    worktree: Option<&Worktree>,
    has_settled_agent_delete: fn(&Document, &Agent) -> bool,
) -> bool {
    match standalone_child_delete_path(row, child, worktree) {
        ChildDeletePath::Refuse => false,
        ChildDeletePath::Numbered => has_settled_agent_delete(row, child),
        ChildDeletePath::Historical => historical_delete_matches(row, child),
    }
}

// formal: core — Preserve the same standalone child route and return the reached numbered receipt's exact error. | Agent aggregate and BSON Document | The first error passes on. | workspace_removal_child_finality::rules::child_delete_path
pub fn qualified_child_delete_checked(
    row: &Document,
    child: &Agent,
    worktree: Option<&Worktree>,
    has_settled_agent_delete: fn(&Document, &Agent) -> Result<bool, SandboxStoreError>,
) -> Result<bool, SandboxStoreError> {
    match standalone_child_delete_path(row, child, worktree) {
        ChildDeletePath::Refuse => Ok(false),
        ChildDeletePath::Numbered => has_settled_agent_delete(row, child),
        ChildDeletePath::Historical => Ok(historical_delete_matches(row, child)),
    }
}

// formal: core — Select the original standalone child route from the linked Worktree and settled Agent. | Agent aggregate and BSON Document | Every observation is passed as stored. | workspace_removal_child_finality::rules::child_delete_path
fn standalone_child_delete_path(
    row: &Document,
    child: &Agent,
    worktree: Option<&Worktree>,
) -> ChildDeletePath {
    if !removal_child_is_settled(ChildDeleteState {
        deleted: child.status == AgentStatus::Deleted,
        has_operation: child.operation_lease().is_some(),
        has_requested_stop: child.requested_stop_reason.is_some(),
        has_active_turn: child.conversation.active_turn.is_some(),
        work_settled: child.work.is_settled(),
    }) {
        return ChildDeletePath::Refuse;
    }
    // A retained operation fence or finality marker requires the numbered
    // reader, even when the historical Delete fields would otherwise qualify.
    child_delete_path(
        child.id.as_str(),
        worktree.map(|tree| ChildWorktree {
            removed: tree.status == WorktreeStatus::Removed,
            agent: tree.agent_id.as_ref().map(|id| id.as_str()),
        }),
        row.get("op_lease").map(|lease| matches!(lease, Bson::Null)),
        row.contains_key("agent_settled_operation"),
        row.contains_key("agent_delete_finality"),
    )
}

// formal: core — Qualify the settled Agent and its removed Worktree using the retained Delete format. | Agent aggregate, BSON and timestamp decoder | The complete route binds both original rows. Numbered evidence goes to the receipt reader on that same row and Agent. Historical evidence goes to historical_child_delete. | workspace_removal_child_finality::rules::qualified_child_delete_path
pub(crate) fn qualified_claimed_child_delete(
    row: &Document,
    child: &Agent,
    worktree: Option<&Worktree>,
    has_settled_agent_delete: fn(&Document, &Agent) -> bool,
) -> bool {
    let settlement = ChildDeleteState {
        deleted: child.status == AgentStatus::Deleted,
        has_operation: child.operation_lease().is_some(),
        has_requested_stop: child.requested_stop_reason.is_some(),
        has_active_turn: child.conversation.active_turn.is_some(),
        work_settled: child.work.is_settled(),
    };
    // A retained operation fence or finality marker requires the numbered
    // reader, even when the historical Delete fields would otherwise qualify.
    let route = qualified_child_delete_path(
        settlement,
        child.id.as_str(),
        worktree.map(|tree| ChildWorktree {
            removed: tree.status == WorktreeStatus::Removed,
            agent: tree.agent_id.as_ref().map(|id| id.as_str()),
        }),
        row.get("op_lease").map(|lease| matches!(lease, Bson::Null)),
        row.contains_key("agent_settled_operation"),
        row.contains_key("agent_delete_finality"),
    );
    child_evidence(route, |route| match route {
        ChildDeletePath::Refuse => false,
        ChildDeletePath::Numbered => has_settled_agent_delete(row, child),
        ChildDeletePath::Historical => historical_delete_matches(row, child),
    })
}

// formal: core — Require the historical Delete time and no pending work. | Timestamp decoder and BSON Document | Both facts come from the same row and Agent. | workspace_removal_child_finality::rules::historical_child_delete
fn historical_delete_matches(row: &Document, child: &Agent) -> bool {
    historical_child_delete(
        child
            .deleted_at
            .as_deref()
            .and_then(layer2_core::seconds_from_rfc3339),
        row.get("work_pending").map(Bson::as_bool),
    )
}
