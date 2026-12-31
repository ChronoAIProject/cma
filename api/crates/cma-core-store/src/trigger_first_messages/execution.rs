//! Prove that the command of a first message may run now, from every row that can forbid it.
use layer2_core::{
    now_rfc3339,
    resource_access::{ResourceAccessStoreError, ResourcePolicyRecord},
    sandbox::{
        agent_io::{AdmittedAgentCommand, TriggerExecutionProof},
        store::{AgentConversationMutation, SandboxStoreError},
        Agent, Sandbox, Workspace, WorkspaceStatus, Worktree, WorktreeStatus,
    },
};
use mongodb::{
    bson::{doc, Document},
    Client, ClientSession, Collection,
};

use super::{corrupt, named_binding, parent_policy, replay, unavailable, BindingRows};
use crate::{
    agent_access_requests::worker_rules::exactly_one_match,
    agent_commands::{lane_records, records::read as read_command},
    transaction_terminal::{guarded::GuardedTerminal as _, publication::start_transaction},
    workspaces::read_workspace,
    worktrees::read_worktree,
    CoreStore,
};

#[doc(hidden)]
pub mod rules;
use rules::{
    agent_executes, attempt_is_fenced, claim_is_current, command_is_ready, is_held_by_cleanup,
    lane_is_free, lineage_is_ready, parent_executes, ClaimProof, LaneProof, LineageProof,
};

const CLEANUP_ADMISSION: &str = "channel_reuse_cleanup_admission";
const CLEANUP_EXECUTION: &str = "channel_reuse_cleanup_execution";
const WORKSPACE_CLEANUP: &str = "owned_workspace_cleanup_admission_v1";

/// The rows that can forbid an execution, and the readers of the application for them.
#[derive(Clone, Copy)]
pub struct ExecutionRows<'a> {
    pub core: &'a CoreStore,
    pub binding: BindingRows<'a>,
    pub agents: &'a Collection<Document>,
    pub command_orders: &'a Collection<Document>,
    pub sandboxes: &'a Collection<Document>,
    pub policies: &'a Collection<Document>,
    pub read_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    pub read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    pub read_policy: fn(&Document) -> Result<ResourcePolicyRecord, ResourceAccessStoreError>,
}

/// What the caller holds of the command.
#[derive(Clone, Copy)]
enum Requirement {
    /// Its own claim, to run the command.
    Claimed,
    /// No claim yet, but the command could be claimed now.
    Claimable,
}

// formal: blocked — Prove an execution in a transaction of its own, which never writes. | MongoDB driver | No choice here. The transaction is aborted after success and refusal alike. | trigger_first_message_execution::a_proof_leaves_no_transaction_open
pub async fn proof(
    client: &Client,
    rows: ExecutionRows<'_>,
    command: &AdmittedAgentCommand,
) -> Result<TriggerExecutionProof, SandboxStoreError> {
    read_only(client, rows, command, Requirement::Claimed).await
}

// formal: blocked — Prove the execution in the transaction that starts it, and hold the Workspace against a cleanup. | MongoDB driver | No choice here. | trigger_first_message_execution::an_execution_holds_its_workspace
pub async fn proof_in_session(
    rows: ExecutionRows<'_>,
    command: &AdmittedAgentCommand,
    session: &mut ClientSession,
) -> Result<TriggerExecutionProof, SandboxStoreError> {
    read_proof(rows, command, session, Requirement::Claimed, true).await
}

// formal: blocked — Prove that the command could be claimed now, in a transaction which never writes. | MongoDB driver | No choice here. | trigger_first_message_execution::only_a_waiting_command_with_a_free_lane_is_ready
pub async fn ready_for_claim(
    client: &Client,
    rows: ExecutionRows<'_>,
    command: &AdmittedAgentCommand,
) -> Result<(), SandboxStoreError> {
    let proof = read_only(client, rows, command, Requirement::Claimable).await;
    proof.map(|_| ())
}

// formal: no decision — Read the proof in a transaction of its own and abort it.
async fn read_only(
    client: &Client,
    rows: ExecutionRows<'_>,
    command: &AdmittedAgentCommand,
    requirement: Requirement,
) -> Result<TriggerExecutionProof, SandboxStoreError> {
    let mut session = client.start_session().await.map_err(unavailable)?;
    start_transaction(&mut session).await.map_err(unavailable)?;
    let proof = read_proof(rows, command, &mut session, requirement, false).await;
    let _ = session.abort_guarded().await;
    proof
}

// formal: blocked — Read every row of an execution in one order and hand them to the Layer 2 proof. | MongoDB driver and the Layer 2 execution proof | A command of another owner than the Sandbox is not found. Every other refusal is made by the function of its row. | trigger_first_message_execution::every_row_can_refuse_an_execution
async fn read_proof(
    rows: ExecutionRows<'_>,
    command: &AdmittedAgentCommand,
    session: &mut ClientSession,
    requirement: Requirement,
    write_fence: bool,
) -> Result<TriggerExecutionProof, SandboxStoreError> {
    let agent = executing_agent(rows, command, session).await?;
    let binding = replay::receipt(rows.binding, &agent, session, false)
        .await?
        .ok_or(SandboxStoreError::Conflict)?;
    binding.require_command(command).map_err(corrupt)?;
    let id = command.receipt.envelope.command_id.as_str();
    let row = find(rows.binding.commands, id, session).await?;
    let current = read_command(&row.ok_or(SandboxStoreError::Conflict)?).map_err(corrupt)?;
    binding.require_command(&current).map_err(corrupt)?;
    match requirement {
        Requirement::Claimed => require_claim(command, &current)?,
        Requirement::Claimable => require_ready(rows, command, &current, session).await?,
    }
    let launch = replay::require_source(rows.binding, &agent, &binding, session, false).await?;
    let parent = executing_parent(rows, &agent, session).await?;
    let workspace = open_workspace(rows, &agent, write_fence, session).await?;
    let worktree = find(
        &rows.core.worktree_rows(),
        agent.worktree_id.as_str(),
        session,
    )
    .await?;
    let worktree = read_worktree(&worktree.ok_or(SandboxStoreError::NotFound)?)?;
    require_lineage(&agent, &parent, &workspace, &worktree)?;
    let policy = find(rows.policies, parent.id.as_str(), session).await?;
    let policy = policy.as_ref().map(rows.read_policy).transpose();
    let (owner, fence) = parent_policy(&parent, policy.map_err(unavailable)?.as_ref());
    if owner != command.receipt.envelope.owner {
        return Err(SandboxStoreError::NotFound);
    }
    TriggerExecutionProof::checked(
        binding,
        launch.as_ref(),
        &current,
        agent,
        parent,
        owner,
        fence,
    )
    .map_err(corrupt)
}

// formal: core — Read the Agent of a command that may still run one. | MongoDB driver | Refuse an Agent with a cleanup before its record is read. Also decided by trigger_first_messages::execution::rules::is_held_by_cleanup. | trigger_first_messages::execution::rules::agent_executes
async fn executing_agent(
    rows: ExecutionRows<'_>,
    command: &AdmittedAgentCommand,
    session: &mut ClientSession,
) -> Result<Agent, SandboxStoreError> {
    let id = command.receipt.envelope.agent_id.as_str();
    let row = find(rows.agents, id, session).await?;
    let row = row.ok_or(SandboxStoreError::NotFound)?;
    if is_held_by_cleanup(row.contains_key(CLEANUP_ADMISSION), false) {
        return Err(SandboxStoreError::Conflict);
    }
    let agent = (rows.read_agent)(&row)?;
    if !agent_executes(
        agent.status.is_live(),
        agent.requested_stop_reason.is_some(),
    ) {
        return Err(SandboxStoreError::NotFound);
    }
    Ok(agent)
}

// formal: core — Require that the caller still holds the stored claim of the command. | Layer 2 command and lease time | Compare the whole claim, and read the clock once. | trigger_first_messages::execution::rules::claim_is_current
fn require_claim(
    supplied: &AdmittedAgentCommand,
    current: &AdmittedAgentCommand,
) -> Result<(), SandboxStoreError> {
    let (lease, held) = (current.work.lease.as_ref(), supplied.work.lease.as_ref());
    let proof = ClaimProof {
        same_claim: lease.map(|lease| &lease.claim) == held.map(|lease| &lease.claim),
        has_ended: current.status.is_terminal(),
        lease_lives: lease.map(|lease| lease.live_at(&now_rfc3339())),
    };
    if claim_is_current(proof) {
        Ok(())
    } else {
        Err(SandboxStoreError::Conflict)
    }
}

// formal: core — Require that the command waits unchanged and that its lane is free. | MongoDB driver and Layer 2 command times | Compare both with one reading of the clock, and read the lane only for a waiting command. Also decided by trigger_first_messages::execution::rules::command_is_ready. | trigger_first_messages::execution::rules::lane_is_free
async fn require_ready(
    rows: ExecutionRows<'_>,
    supplied: &AdmittedAgentCommand,
    current: &AdmittedAgentCommand,
    session: &mut ClientSession,
) -> Result<(), SandboxStoreError> {
    let now = now_rfc3339();
    let waits = current.awaiting_claim(&now);
    if !command_is_ready(current == supplied, waits, current.queue_expired(&now)) {
        return Err(SandboxStoreError::Conflict);
    }
    let agent = current.receipt.envelope.agent_id.as_str();
    let row = find(rows.command_orders, agent, session).await?;
    let row = row.ok_or(SandboxStoreError::Conflict)?;
    let lane = lane_records::read(&row, agent).map_err(corrupt)?;
    let expired = current.work.lease.as_ref();
    let proof = LaneProof {
        is_leased: lane.lease.as_ref().is_some_and(|lease| lease.live_at(&now)),
        order: current.receipt.agent_order,
        last_order: lane.last_order,
        expired_fence: expired.map(|lease| lease.claim.fence),
        next_fence: lane.next_fence,
    };
    if lane_is_free(proof) {
        Ok(())
    } else {
        Err(SandboxStoreError::Conflict)
    }
}

/// The guards of an execution keep their own part in its transaction. This proof also refuses a
/// parent that a cleanup has excluded.
// formal: core — Read the Sandbox of an Agent that may still run a command. | MongoDB driver | Read the record for its status, and then the row again for the mark of a cleanup. Also decided by trigger_first_messages::execution::rules::is_held_by_cleanup. | trigger_first_messages::execution::rules::parent_executes
async fn executing_parent(
    rows: ExecutionRows<'_>,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<Sandbox, SandboxStoreError> {
    let id = agent.sandbox_id.as_str();
    let row = find(rows.sandboxes, id, session).await?;
    let parent = (rows.read_sandbox)(&row.ok_or(SandboxStoreError::NotFound)?)?;
    if !parent_executes(parent.status) {
        return Err(SandboxStoreError::NotFound);
    }
    let row = find(rows.sandboxes, parent.id.as_str(), session).await?;
    let row = row.ok_or(SandboxStoreError::NotFound)?;
    if is_held_by_cleanup(false, row.contains_key(CLEANUP_EXECUTION)) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(parent)
}

// formal: core — Read the Workspace of an execution that no cleanup holds. | MongoDB driver | The transaction that starts an execution raises the fence of the Workspace, and every other one only reads both marks. Also decided by agent_access_requests::worker_rules::exactly_one_match. | trigger_first_messages::execution::rules::is_held_by_cleanup
async fn open_workspace(
    rows: ExecutionRows<'_>,
    agent: &Agent,
    write_fence: bool,
    session: &mut ClientSession,
) -> Result<Workspace, SandboxStoreError> {
    let workspaces = rows.core.workspace_rows();
    let id = agent.workspace_id.as_str();
    if write_fence {
        let held = workspaces
            .update_one(
                doc! {
                    "_id": id,
                    CLEANUP_EXECUTION: {"$exists": false},
                    WORKSPACE_CLEANUP: {"$exists": false},
                },
                doc! {"$inc": {"owned_workspace_execution_fence": 1_i64}},
            )
            .session(&mut *session)
            .await
            .map_err(unavailable)?;
        if !exactly_one_match(held.matched_count) {
            return Err(SandboxStoreError::Conflict);
        }
    }
    let row = find(&workspaces, id, session).await?;
    let row = row.ok_or(SandboxStoreError::NotFound)?;
    let (admission, execution) = (WORKSPACE_CLEANUP, CLEANUP_EXECUTION);
    if !write_fence && is_held_by_cleanup(row.contains_key(admission), row.contains_key(execution))
    {
        return Err(SandboxStoreError::Conflict);
    }
    read_workspace(&row)
}

// formal: core — Require one ready line from the Sandbox to the Agent. | Layer 2 records | Compare the stored owner and parent of each record. | trigger_first_messages::execution::rules::lineage_is_ready
fn require_lineage(
    agent: &Agent,
    parent: &Sandbox,
    workspace: &Workspace,
    worktree: &Worktree,
) -> Result<(), SandboxStoreError> {
    let proof = LineageProof {
        sandbox: parent.id.as_str(),
        workspace: workspace.id.as_str(),
        agent: agent.id.as_str(),
        owner: agent.owner.as_str(),
        workspace_sandbox: workspace.sandbox_id.as_str(),
        workspace_owner: workspace.owner.as_str(),
        workspace_is_ready: workspace.status == WorkspaceStatus::Ready,
        worktree_agent: worktree.agent_id.as_ref().map(|id| id.as_str()),
        worktree_workspace: worktree.workspace_id.as_str(),
        worktree_sandbox: worktree.sandbox_id.as_str(),
        worktree_owner: worktree.owner.as_str(),
        worktree_is_ready: worktree.status == WorktreeStatus::Ready,
    };
    if lineage_is_ready(proof) {
        Ok(())
    } else {
        Err(SandboxStoreError::Conflict)
    }
}

// formal: core — Let a conversation change keep its binding, and count an attempt only under an execution. | MongoDB driver and Layer 2 binding | Prove the bound command from the stored Agent before the attempts are compared. | trigger_first_messages::execution::rules::attempt_is_fenced
pub async fn require_mutation(
    rows: BindingRows<'_>,
    current: &Agent,
    mutation: &AgentConversationMutation,
    session: &mut ClientSession,
) -> Result<(), SandboxStoreError> {
    let binding = replay::receipt(rows, current, session, false).await?;
    if binding.as_ref() != named_binding(&mutation.agent) {
        return Err(SandboxStoreError::Conflict);
    }
    let mut attempts = None;
    if let Some(binding) = binding {
        binding.require_agent(&mutation.agent).map_err(corrupt)?;
        replay::require_command(rows, current, session, false).await?;
        let attempt = |agent: &Agent| {
            let message = agent.conversation.first_message.as_ref();
            message.map(|message| message.attempt)
        };
        let before = attempt(current).ok_or(SandboxStoreError::Conflict)?;
        let after = attempt(&mutation.agent).ok_or(SandboxStoreError::Conflict)?;
        attempts = Some((before, after));
    }
    if attempt_is_fenced(attempts, mutation.trigger_execution_fence.is_some()) {
        Ok(())
    } else {
        Err(SandboxStoreError::Conflict)
    }
}

// formal: no decision — Read one row by its identity in the caller's transaction.
async fn find(
    rows: &Collection<Document>,
    id: &str,
    session: &mut ClientSession,
) -> Result<Option<Document>, SandboxStoreError> {
    rows.find_one(doc! {"_id": id})
        .session(session)
        .await
        .map_err(unavailable)
}
