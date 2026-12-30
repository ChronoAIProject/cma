//! Check durable evidence for Agent controls that need no runtime operation.

use layer2_core::sandbox::{
    Agent, AgentOrigin, AgentStatus, Sandbox, SandboxOrigin, SandboxStatus, Workspace,
    WorkspaceOrigin, WorkspaceStatus, Worktree, WorktreeStatus,
};
use mongodb::bson::{Bson, Document};

pub mod rules;

pub const EFFECT_WITNESSES: &[&str] = &[
    "startup_open_payload",
    "startup_open_provenance",
    "startup_ready_receipt",
    "startup_purge_reservation",
    "startup_failure_receipt",
    "owner_stop_acknowledgement",
];

// formal: core — Read the original BSON witnesses and require both strict empty arrays. | undispatched_control::rules::persisted_journal_empty
pub fn persisted_journal_is_empty(row: &Document) -> bool {
    let has_witness = EFFECT_WITNESSES
        .iter()
        .any(|field| row.contains_key(*field));
    let work = row
        .get_document("record")
        .and_then(|record| record.get_document("work"))
        .ok();
    rules::persisted_journal_empty(
        has_witness,
        work.and_then(|work| work.get_array("receipts").ok())
            .map(Vec::len),
        work.and_then(|work| work.get_array("cleanup_debt").ok())
            .map(Vec::len),
    )
}

// formal: core — Project the Agent's journal fields into the durable absence check. | undispatched_control::rules::journal_empty
pub fn empty_effect_journal(row: &Document, agent: &Agent) -> bool {
    rules::journal_empty(
        agent.work.original_open.is_none(),
        agent.work.worktree_recoveries.is_empty(),
        agent.work.cleanup_not_before.is_none(),
        agent.work.pre_restart_command_order.is_none(),
        persisted_journal_is_empty(row),
    )
}

/// Only the explicit lifecycle reservation and empty persisted journal prove
/// absence. A borrowed runtime, missing binding, or unacknowledged Open does not.
// formal: core — Combine the domain admission witness and verified journal decision. | undispatched_control::rules::no_open
pub fn no_open_record(row: &Document, agent: &Agent) -> bool {
    rules::no_open(
        agent.has_no_runtime_effects(),
        empty_effect_journal(row, agent),
    )
}

// formal: core — Project stored lineage and lifecycle statuses into local-control eligibility. | undispatched_control::rules::qualifies
pub fn qualifies(
    row: &Document,
    agent: &Agent,
    sandbox: &Sandbox,
    workspace: &Workspace,
    worktree: &Worktree,
) -> bool {
    let agent_operation = match &agent.origin {
        AgentOrigin::Lifecycle { operation_id } => Some(operation_id.as_str()),
        _ => None,
    };
    let parent_operation = match &sandbox.origin {
        SandboxOrigin::Lifecycle { operation_id } => Some(operation_id.as_str()),
        _ => None,
    };
    rules::qualifies(
        agent_operation,
        parent_operation,
        matches!(
            sandbox.status,
            SandboxStatus::Provisioning | SandboxStatus::Active
        ),
        matches!(workspace.origin, WorkspaceOrigin::SandboxProfile { .. })
            && workspace.origin_matches_sandbox_profile(sandbox),
        matches!(
            worktree.status,
            WorktreeStatus::Creating | WorktreeStatus::Failed
        ),
        no_open_record(row, agent),
    )
}

// formal: core — Project the Workspace state into the stored stop gate. | undispatched_control::rules::stop_gate
pub fn stop_gate(status: WorkspaceStatus, local_claim: bool) -> rules::StopGate {
    let state = match status {
        WorkspaceStatus::Ready | WorkspaceStatus::Removing => rules::WorkspaceState::Available,
        WorkspaceStatus::Preparing => rules::WorkspaceState::Preparing,
        WorkspaceStatus::Failed | WorkspaceStatus::Removed => rules::WorkspaceState::Unavailable,
    };
    rules::stop_gate(state, local_claim)
}

// formal: core — Select the transaction branch from the claimed Agent and stored Sandbox. | undispatched_control::rules::publication_plan
pub fn local_publication(
    status: AgentStatus,
    sandbox_status: SandboxStatus,
    no_runtime: bool,
    undispatched: bool,
) -> rules::PublicationPlan {
    let control = match status {
        AgentStatus::Stopping => rules::ControlStatus::Stopping,
        AgentStatus::Deleting => rules::ControlStatus::Deleting,
        _ => rules::ControlStatus::Other,
    };
    rules::publication_plan(
        control,
        sandbox_status == SandboxStatus::Paused,
        no_runtime,
        undispatched,
    )
}

// formal: core — Decode only the retained signed integer widths before checking the fence. | undispatched_control::rules::positive_offline_fence
pub fn offline_sandbox_fence(row: &Document) -> Option<u64> {
    let lease = row.get_document("op_lease").ok()?;
    let fence = match lease.get("op_fence") {
        Some(Bson::Int32(fence)) => Some(i64::from(*fence)),
        Some(Bson::Int64(fence)) => Some(*fence),
        _ => None,
    };
    rules::positive_offline_fence(fence)
}

// formal: core — Project the original ready and pinned-Open BSON keys before checking target identity. | undispatched_control::rules::materialization_key
pub fn offline_materialization_key<'a>(
    row: &'a Document,
    target: rules::OfflineTarget<'_>,
) -> Option<&'a str> {
    let ready = (|| {
        let proof = row
            .get_document("startup_ready_receipt")
            .ok()?
            .get_document("proof")
            .ok()?;
        Some(rules::ReadyWitness {
            agent: proof.get_str("agent_id").ok()?,
            path: proof.get_str("worktree_path").ok()?,
            key: proof.get_str("effect_key").ok()?,
        })
    })();
    let pinned = (|| {
        let payload = row.get_document("startup_open_payload").ok()?;
        let resources = payload.get_document("resources").ok()?;
        let worktree = resources.get_document("worktree").ok()?;
        Some(rules::PinnedOpenWitness {
            agent: resources.get_str("agent_id").ok()?,
            workspace: worktree.get_str("workspace").ok()?,
            worktree: worktree.get_str("name").ok()?,
            key: payload.get_str("rt_op_id").ok()?,
        })
    })();
    rules::materialization_key(target, ready, pinned)
}
