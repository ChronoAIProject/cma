//! Publish a started Agent as ready: its proof, the state that it reaches, and the end of its lease.
use cma_kit_mongo::{record_bson, signed};
use futures_util::future::BoxFuture;
use layer2_core::{
    ids::{AgentCommandId, AgentId, SandboxId},
    profiles::{content_digest, SkillRef},
    sandbox::{
        agent_capacity_recovery::state::OriginalOpenReceipt,
        store::{AgentStartupClaim, AgentStartupPublication, AgentStartupReady},
        Agent, AgentLogEntry, AgentLogKind, AgentStatus, ResolvedAgentSkill, SandboxEvent,
        SandboxEventKind, Worktree, WorktreeStatus,
    },
    seconds_from_rfc3339,
};
use layer3_adapter::wire::v4::OpenAgentCompletePayload;
use mongodb::{
    bson::{deserialize_from_bson, doc, Document},
    ClientSession,
};

use super::aggregate_writes::advance_worktree;
use crate::{
    agent_admission_errors::ApplyError,
    agent_failure_pacing::ownership::SETTLED_OPERATION,
    agent_log_reader_rules::legacy_append_sequence,
    agent_runtime_attachment::rules::{hex_accepted, name_accepted},
    guarded::{transition_with_fence, GuardedWriteError},
    sandbox_storage::event_append::EventAppendError,
    startup_open::{resolved_skills, startup_attachment, startup_open_provenance, RESOLVED_SKILLS},
    CoreStore,
};

pub mod rules;
use rules::{
    changed_later, finished, open_proved, request_proved, tree_opened, AskedOpen, CheckedOut,
    OpenRequest, ProvedOpen, ReadyAnswer,
};

/// The field of an Agent that keeps the receipt of its start.
pub const READY_RECEIPT: &str = "startup_ready_receipt";

impl From<ReadyAnswer> for AgentStartupPublication {
    // formal: blocked — Name each answer of the rules for the worker. | Layer 2 type without a verified export | One name for each answer. | startup_ready::each_answer_keeps_its_name
    fn from(answer: ReadyAnswer) -> Self {
        match answer {
            ReadyAnswer::Committed => Self::Committed,
            ReadyAnswer::Replayed => Self::Replayed,
            ReadyAnswer::Unresolved => Self::Unresolved,
            ReadyAnswer::StaleFence => Self::StaleFence,
            ReadyAnswer::Superseded => Self::Superseded,
        }
    }
}

/// Whether the runtime opened the conversation and the Worktree that this claim asked for.
// formal: core — Check the open, its request digest, its conversation name and its Worktree. | Rust text, deterministic effect key | Format the branch of the effect, and read the white space and control characters of the name. Also decided by agent_runtime_attachment::rules::hex_accepted, agent_runtime_attachment::rules::name_accepted, agent_worker_transaction::startup_ready::rules::tree_opened. | agent_worker_transaction::startup_ready::rules::open_proved
pub fn valid_ready_proof(claim: &AgentStartupClaim, proof: &AgentStartupReady) -> bool {
    let (lease, agent) = (&claim.lease, claim.agent.id.as_str());
    let effect = lease
        .effect_keys(agent)
        .supervisor_operation_key("open_agent_complete");
    let proved = ProvedOpen {
        agent: proof.agent_id.as_str(),
        effect: &proof.effect_key,
        fence: proof.authority_fence,
        generation: proof.runtime_generation,
    };
    let asked = AskedOpen {
        kind: lease.op_kind,
        phase: lease.phase,
        agent,
        effect: effect.as_str(),
        fence: lease.op_fence,
        generation: claim.agent.conversation.runtime_generation,
    };
    let name = &proof.conversation_id;
    let (trimmed, control) = (name.trim() == name, name.chars().any(char::is_control));
    let tree = CheckedOut {
        path: &proof.worktree_path,
        branch: &proof.worktree_branch,
        base: &proof.worktree_base_commit,
    };
    open_proved(&proved, &asked)
        && hex_accepted(proof.open_request_sha256.as_bytes(), 64)
        && name_accepted(name.len(), trimmed, control)
        && tree_opened(
            &tree,
            &claim.worktree.path,
            &format!("cma/{}-{effect}", claim.worktree.name),
            claim.workspace.resolved_commit.as_deref(),
            &claim.worktree.base_commit,
        )
}

/// Everything that the publication of a started Agent writes.
pub struct ReadyState {
    pub next: Agent,
    pub tree: Worktree,
    pub logs: [AgentLogEntry; 2],
    pub receipt: Document,
    pub attachment: Document,
    pub at: String,
}

/// The ready Agent and its receipt, or nothing when the row does not hold the proved request.
// formal: core — Compare the stored request with the proof before the next state is built. | BSON, wire payload and Layer 2 transitions | An unreadable request proves nothing. Layer 2 validates the next Agent and Worktree. Also decided by agent_worker_transaction::startup_ready::rules::changed_later. | agent_worker_transaction::startup_ready::rules::request_proved
pub fn ready_state<E>(
    (row, current, worktree): (&Document, &Agent, &Worktree),
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    at: &str,
    validate_selection: impl FnOnce(&[SkillRef], &[ResolvedAgentSkill]) -> Result<(), E>,
) -> Result<Option<ReadyState>, GuardedWriteError> {
    let Some(provenance) = startup_open_provenance(claim) else {
        return Ok(None);
    };
    let sent_from = record_bson(&provenance).map_err(invalid)?;
    let payload = row.get("startup_open_payload").cloned();
    let payload = payload.map(deserialize_from_bson::<OpenAgentCompletePayload>);
    let Some(Ok(payload)) = payload else {
        return Ok(None);
    };
    let digest = content_digest(&payload).map_err(invalid)?;
    let stored = OpenRequest {
        operation: &payload.rt_op_id,
        agent: payload.resources.agent_id.as_str(),
        workspace: &payload.resources.worktree.workspace,
        worktree: &payload.resources.worktree.name,
        base: &payload.resources.base,
        digest: &digest,
    };
    let expected = OpenRequest {
        operation: &proof.effect_key,
        agent: claim.agent.id.as_str(),
        workspace: &claim.workspace.name,
        worktree: &claim.worktree.name,
        base: &proof.worktree_base_commit,
        digest: &proof.open_request_sha256,
    };
    let same_source = row.get("startup_open_provenance") == Some(&sent_from);
    if !request_proved(same_source, &stored, &expected) {
        return Ok(None);
    }
    let attachment =
        startup_attachment(claim, proof, &provenance).map_err(GuardedWriteError::Invalid)?;
    let changed = &current.updated_at;
    let later = changed_later(seconds_from_rfc3339(changed), seconds_from_rfc3339(at));
    let at = if later { changed.as_str() } else { at };

    let mut tree = worktree.clone();
    tree.branch.clone_from(&proof.worktree_branch);
    tree.base_commit.clone_from(&proof.worktree_base_commit);
    tree.transition(WorktreeStatus::Ready).map_err(invalid)?;
    let skills =
        resolved_skills(row, current, &payload, None, validate_selection).map_err(invalid)?;
    let mut next = current.clone();
    next.work.resolved_skills = Some(skills);
    next.conversation.conversation_id = Some(proof.conversation_id.clone());
    next.conversation.runtime_generation = Some(proof.runtime_generation);
    next.transition(AgentStatus::Ready, at.to_owned(), None)
        .map_err(invalid)?;
    next.work.settle(at.to_owned());
    next.hydrate_operation_fence(claim.lease.op_fence);
    let (operation, fence) = (claim.lease.op_id.clone(), claim.lease.originating_fence());
    let opened = OriginalOpenReceipt::from_startup(operation, fence, proof, at.to_owned())
        .ok_or_else(|| invalid("invalid original Agent Open receipt"))?;
    next.work.original_open = Some(opened);
    let head = current.conversation.last_seq;
    let logs = ready_logs(&current.id, head, proof, at)?;
    next.conversation.last_seq = logs[1].seq;
    next.validate_conversation().map_err(invalid)?;

    let claimed_head = claim.agent.conversation.last_seq;
    let receipt = doc! {
        "operation_id": &claim.lease.op_id,
        "originating_fence": i64::try_from(fence).map_err(invalid)?,
        "open_request_sha256": &proof.open_request_sha256,
        "open_provenance": sent_from,
        "resolved_skills": record_bson(&next.work.resolved_skills).map_err(invalid)?,
        "worktree_source": record_bson(&claim.worktree).map_err(invalid)?,
        "owner_member": &claim.lease.owner_member,
        "receiver_epoch": record_bson(&claim.receiver_epoch).map_err(invalid)?,
        "agent_created_at": &current.created_at,
        "proof": record_bson(proof).map_err(invalid)?,
        "worktree": record_bson(&tree).map_err(invalid)?,
        "first_command": record_bson(&claim.first_command).map_err(invalid)?,
        "first_command_hold": record_bson(&claim.first_command_hold).map_err(invalid)?,
        "claim_log_head": signed(claimed_head, "claimed log head").map_err(invalid)?,
        "source_log_head": signed(head, "Ready source log head").map_err(invalid)?,
        "logs": record_bson(&logs).map_err(invalid)?,
    };
    let at = at.to_owned();
    Ok(Some(ReadyState {
        next,
        tree,
        logs,
        receipt,
        attachment,
        at,
    }))
}

/// The two entries of a start: its conversation is open, and the Agent is ready.
// formal: core — Number both entries directly after the read position. | Typed log entries | A position beyond the largest number is refused. | agent_log_reader_rules::legacy_append_sequence
pub fn ready_logs(
    agent: &AgentId,
    head: u64,
    proof: &AgentStartupReady,
    at: &str,
) -> Result<[AgentLogEntry; 2], GuardedWriteError> {
    let entry = |offset: u64, kind| -> Result<AgentLogEntry, GuardedWriteError> {
        let seq = legacy_append_sequence(head, offset);
        Ok(AgentLogEntry {
            agent_id: agent.clone(),
            seq: seq.ok_or_else(|| invalid("Agent log sequence overflow"))?,
            appended_at: at.to_owned(),
            kind,
        })
    };
    let opened = AgentLogKind::ConversationOpened {
        conversation_id: proof.conversation_id.clone(),
        runtime_generation: proof.runtime_generation,
    };
    let ready = AgentLogKind::StatusChanged {
        from: AgentStatus::Starting,
        to: AgentStatus::Ready,
    };
    Ok([entry(0, opened)?, entry(1, ready)?])
}

/// The event of a started Agent.
// formal: no decision — Name the change of this Agent from starting to ready.
pub fn startup_event(agent: &Agent) -> SandboxEventKind {
    SandboxEventKind::AgentStatusChanged {
        agent_id: agent.id.clone(),
        from: AgentStatus::Starting,
        to: AgentStatus::Ready,
    }
}

/// Append one event of a Sandbox, with everything that follows from it.
pub type AppendEvent<S> = for<'a> fn(
    &'a S,
    (&'a SandboxId, &'a str),
    SandboxEventKind,
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<SandboxEvent, EventAppendError>>;

/// Release the first command of an Agent that became ready under this fence.
pub type ReleaseCommand<S> = for<'a> fn(
    &'a S,
    (&'a AgentId, &'a AgentCommandId),
    u64,
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), GuardedWriteError>>;

/// What the application adds to the end of a startup.
pub struct FinishSteps<S> {
    pub append_event: AppendEvent<S>,
    pub release: ReleaseCommand<S>,
}

impl CoreStore {
    /// Write the Worktree and the event, release the first command, then end the lease.
    ///
    /// The Agent keeps the fence of the ended operation for its replay and for a preemption.
    // formal: core — End the lease of a started Agent as the last write of its publication. | MongoDB driver and BSON | The Worktree, the event and the first command come first, in this order, and every refusal ends the publication. | agent_worker_transaction::startup_ready::rules::finished
    pub async fn finish_startup<S: Sync>(
        &self,
        (store, steps): (&S, &FinishSteps<S>),
        claim: &AgentStartupClaim,
        worktree: &Worktree,
        (next, tree, at): (&Agent, &Worktree, &str),
        session: &mut ClientSession,
    ) -> Result<AgentStartupPublication, GuardedWriteError> {
        advance_worktree(self, worktree, tree, session)
            .await
            .map_err(worktree_failure)?;
        let place = (&next.sandbox_id, at);
        let event = (steps.append_event)(store, place, startup_event(next), session)
            .await
            .map_err(event_failure)?;
        let fence = claim.lease.op_fence;
        if let Some(first) = &claim.first_command {
            let command = (&next.id, &first.envelope.command_id);
            (steps.release)(store, command, fence, session).await?;
        }
        let ended = doc! {
            "operation_id": &claim.lease.op_id,
            "op_fence": i64::try_from(fence).map_err(invalid)?,
            "observation_generation": i64::try_from(next.revision).map_err(invalid)?,
        };
        let change = doc! {
            "$set": {
                "startup_ready_receipt.sandbox_event": record_bson(&event).map_err(invalid)?,
                (SETTLED_OPERATION): ended,
            },
            "$unset": {
                "op_lease.op_id": "", "op_lease.op_kind": "", "op_lease.owner_member": "",
                "op_lease.lease_until_ms": "", "op_lease.deadline_at_ms": "",
                "op_lease.phase": "", "op_lease.admitted_fence": "",
                "startup_receiver_epoch": "", "startup_open_payload": "",
                "startup_open_provenance": "", (RESOLVED_SKILLS): "",
            },
        };
        let (agents, id) = (self.agents(), next.id.as_str());
        let released = transition_with_fence(&agents, session, id, fence, "ready", change).await?;
        Ok(finished(released).into())
    }
}

// formal: blocked — Keep a driver error, and report every other refusal as a lost Worktree. | MongoDB driver error inside the shared error | One name for each kind of failure. | startup_ready::a_lost_worktree_ends_the_publication
fn worktree_failure(error: ApplyError) -> GuardedWriteError {
    match error {
        ApplyError::Driver(error) => error.into(),
        ApplyError::Domain(_) | ApplyError::AgentDuplicate => {
            invalid("Agent startup publication lost Worktree authority")
        }
    }
}

// formal: blocked — Keep a driver error, and report a refused event with its text. | MongoDB driver error inside the shared error | One name for each kind of failure. | startup_ready::a_refused_event_ends_the_publication
fn event_failure(error: EventAppendError) -> GuardedWriteError {
    match error {
        EventAppendError::Driver(error) => error.into(),
        EventAppendError::Domain(error) => invalid(error),
    }
}

/// An unreadable or unwritable startup, with its reason.
// formal: blocked — Report a startup that cannot be stored or read with the text of its reason. | Rust formatting | The text is kept. | startup_ready::a_lost_worktree_ends_the_publication
pub(super) fn invalid(error: impl std::fmt::Display) -> GuardedWriteError {
    GuardedWriteError::Invalid(error.to_string())
}
