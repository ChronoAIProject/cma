//! Read the publication of a started Agent back from its receipt.
use cma_kit_mongo::record_bson;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    agent_io::AdmissionReceipt,
    lifecycle::ActiveOpLease,
    store::{AgentStartupClaim, AgentStartupPublication, AgentStartupReady},
    Agent, AgentLogEntry, SandboxEvent,
};
use mongodb::{
    bson::{deserialize_from_bson, doc, Bson, Document},
    ClientSession,
};
use serde::Serialize;

use super::{
    startup_parents::{same_startup_parents, ReadSandbox},
    startup_ready::{
        invalid, ready_logs,
        rules::{fence_refusal, ReadyAnswer},
        startup_event, READY_RECEIPT,
    },
};
use crate::{
    agent_log_codec::{log_id, read_entry},
    agent_log_segment_reads::range_transaction,
    agent_log_segments::{
        log_store::AgentLogs,
        read_observation::ReadPort,
        startup_failure::claim::{StartupCommandWitness, StartupHierarchy},
        writer_commit::rules::stored_exactly,
        TransactionLogError,
    },
    agent_runtime_attachment::rules::{
        conversation_attached, startup_agent, tree_proved, StartupAgent,
    },
    guarded::{check_fence, GuardedWriteError},
    sandbox_storage::event_records::{event_id, read_event},
    startup_open::{
        startup_attachment, startup_command_operation, startup_open_provenance, RESOLVED_SKILLS,
    },
    CoreStore,
};

pub mod rules;
use rules::{
    claim_repeated, command_kept, entries_reached, event_named, open_settled, receipt_named,
    skills_kept, source_head, still_serving, worktree_kept, ReadyClaim, ReadyReceipt,
    RepeatedClaim, StoredHead,
};

/// Read the first command that an Agent was admitted with.
pub type FirstCommand<A> =
    for<'a> fn(
        &'a A,
        &'a Document,
        &'a Agent,
        &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<StartupCommandWitness, GuardedWriteError>>;

/// Whether the first command was released by the publication under this lease.
pub type CommandReleased<A> = for<'a> fn(
    &'a A,
    (&'a Agent, &'a ActiveOpLease),
    &'a AdmissionReceipt,
    &'a Document,
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<bool, GuardedWriteError>>;

/// What the application reads for the receipt of a start.
pub struct ReadbackSteps<A> {
    pub read_sandbox: ReadSandbox,
    pub first_command: FirstCommand<A>,
    pub released: CommandReleased<A>,
}

impl CoreStore {
    /// The refusal of a claim whose fence is no longer the current one.
    // formal: core — Name the refusal of a claim below a later fence or after its operation. | MongoDB driver | The fence is read in the caller's session. | agent_worker_transaction::startup_ready::rules::fence_refusal
    pub async fn startup_fenced_out(
        &self,
        claim: &AgentStartupClaim,
        session: &mut ClientSession,
    ) -> Result<Option<AgentStartupPublication>, GuardedWriteError> {
        let (agents, id) = (self.agents(), claim.agent.id.as_str());
        let check = check_fence(&agents, session, id, claim.lease.op_fence).await?;
        Ok(fence_refusal(check).map(Into::into))
    }

    /// What the stored receipt proves about the publication of this claim.
    ///
    /// Without a receipt, or when any row differs from it, the publication stays unresolved.
    // formal: core — A receipt of another claim supersedes this one. Its own receipt proves a replay only with every row that it wrote. | BSON and typed records | Also decided by agent_worker_transaction::startup_readback::rules::claim_repeated, agent_worker_transaction::startup_readback::rules::still_serving, agent_runtime_attachment::rules::startup_agent, agent_runtime_attachment::rules::conversation_attached. | agent_worker_transaction::startup_readback::rules::receipt_named
    pub async fn read_startup_receipt<A: Sync, P: ReadPort>(
        &self,
        (store, steps): (AgentLogs<'_, A, P>, &ReadbackSteps<A>),
        claim: &AgentStartupClaim,
        proof: &AgentStartupReady,
        (row, current): (&Document, &Agent),
        session: &mut ClientSession,
    ) -> Result<AgentStartupPublication, GuardedWriteError> {
        let Ok(receipt) = row.get_document(READY_RECEIPT) else {
            return Ok(ReadyAnswer::Unresolved.into());
        };
        let stored = ReadyReceipt {
            operation: receipt.get_str("operation_id").ok(),
            fence: receipt.get_i64("originating_fence").ok(),
            member: receipt.get_str("owner_member").ok(),
            created_at: receipt.get_str("agent_created_at").ok(),
            request: receipt.get_str("open_request_sha256").ok(),
        };
        let claimed = ReadyClaim {
            operation: &claim.lease.op_id,
            fence: claim.lease.originating_fence(),
            member: &claim.lease.owner_member,
            created_at: &claim.agent.created_at,
            request: &proof.open_request_sha256,
        };
        let conversation = &current.conversation;
        let opened = conversation_attached(
            conversation.conversation_id.as_deref(),
            conversation.runtime_generation,
            &proof.conversation_id,
            proof.runtime_generation,
        );
        if !receipt_named(&stored, &claimed)
            || !startup_agent(&names(current), &names(&claim.agent))
            || !still_serving(current.status, opened)
        {
            return Ok(ReadyAnswer::Superseded.into());
        }
        let repeated = RepeatedClaim {
            worktree: repeats(receipt, "worktree_source", &claim.worktree)?,
            receiver: repeats(receipt, "receiver_epoch", &claim.receiver_epoch)?,
            proof: repeats(receipt, "proof", proof)?,
            first_command: repeats(receipt, "first_command", &claim.first_command)?,
            first_command_hold: repeats(receipt, "first_command_hold", &claim.first_command_hold)?,
        };
        if !claim_repeated(repeated) {
            return Ok(ReadyAnswer::Superseded.into());
        }
        let source = (store, steps);
        let stands = self
            .receipt_stands(source, claim, proof, (row, receipt), current, session)
            .await?;
        Ok(if stands {
            ReadyAnswer::Replayed.into()
        } else {
            ReadyAnswer::Unresolved.into()
        })
    }

    // formal: core — Find the parents, the first command, the event and both log entries exactly as the receipt names them. | MongoDB driver, BSON and typed records | Read them in this order and stop at the first difference. Also decided by agent_worker_transaction::startup_readback::rules::skills_kept, agent_worker_transaction::startup_readback::rules::command_kept, agent_worker_transaction::startup_readback::rules::source_head, agent_worker_transaction::startup_readback::rules::entries_reached, agent_log_segments::writer_commit::rules::stored_exactly. | agent_worker_transaction::startup_readback::rules::open_settled
    async fn receipt_stands<A: Sync, P: ReadPort>(
        &self,
        (store, steps): (AgentLogs<'_, A, P>, &ReadbackSteps<A>),
        claim: &AgentStartupClaim,
        proof: &AgentStartupReady,
        (row, receipt): (&Document, &Document),
        current: &Agent,
        session: &mut ClientSession,
    ) -> Result<bool, GuardedWriteError> {
        let parents = self.startup_hierarchy(current, steps.read_sandbox, session);
        let Some(parents) = parents.await? else {
            return Ok(false);
        };
        let Some(provenance) = startup_open_provenance(claim) else {
            return Ok(false);
        };
        let attachment =
            startup_attachment(claim, proof, &provenance).map_err(GuardedWriteError::Invalid)?;
        let attached = row.get_document("runtime_attachment").ok() == Some(&attachment);
        let request = [
            "startup_open_provenance",
            "startup_open_payload",
            RESOLVED_SKILLS,
        ];
        let leftover = request.iter().any(|field| row.contains_key(field));
        let provenance = repeats(receipt, "open_provenance", &provenance)?;
        let named = receipt.contains_key("resolved_skills");
        let skills = &current.work.resolved_skills;
        let named = named.then(|| repeats(receipt, "resolved_skills", skills));
        if !open_settled(provenance, attached, leftover) || !skills_kept(named.transpose()?) {
            return Ok(false);
        }
        if !worktree_stands(&parents, claim, proof, receipt)? {
            return Ok(false);
        }
        let first = (steps.first_command)(store.application, row, current, session).await;
        let Some(first) = readable(first)? else {
            return Ok(false);
        };
        let same_command = first.receipt == claim.first_command;
        if !command_kept(same_command, first.hold == claim.first_command_hold) {
            return Ok(false);
        }
        if let Some(command) = &claim.first_command {
            let lease = &claim.lease;
            let operation = startup_command_operation(row, current, lease).map_err(invalid)?;
            let released = (steps.released)(
                store.application,
                (current, lease),
                command,
                &operation,
                session,
            );
            if !released.await? {
                return Ok(false);
            }
        }
        if !self.startup_event_stands(current, receipt, session).await? {
            return Ok(false);
        }
        let logs = receipt.get("logs").cloned();
        let Some(Ok(logs)) = logs.map(deserialize_from_bson::<[AgentLogEntry; 2]>) else {
            return Ok(false);
        };
        let claimed_head = claim.agent.conversation.last_seq;
        let at_claim = stored_head(receipt.get("claim_log_head"));
        let at_ready = stored_head(receipt.get("source_log_head"));
        let Some(head) = source_head(claimed_head, at_claim, at_ready) else {
            return Ok(false);
        };
        let written = ready_logs(&claim.agent.id, head, proof, &logs[0].appended_at)?;
        let last = logs[1].seq;
        if !entries_reached(logs == written, last, current.conversation.last_seq) {
            return Ok(false);
        }
        let published = range_transaction(store, current, session, head, last, false)
            .await
            .map_err(log_failure)?;
        if let Some(published) = published {
            return Ok(published == logs);
        }
        let rows = self.agent_log_rows();
        for entry in &logs {
            let row = rows
                .find_one(doc! {"_id": log_id(&current.id, entry.seq)})
                .session(&mut *session)
                .await?;
            let stored = row.as_ref().map(read_entry).transpose().map_err(invalid)?;
            if !stored_exactly(stored.as_ref(), entry, <AgentLogEntry as PartialEq>::eq) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    // formal: core — Find the event of this start exactly as the receipt names it. | MongoDB driver and typed equality | An unreadable event in the receipt proves nothing. Also decided by agent_log_segments::writer_commit::rules::stored_exactly. | agent_worker_transaction::startup_readback::rules::event_named
    async fn startup_event_stands(
        &self,
        agent: &Agent,
        receipt: &Document,
        session: &mut ClientSession,
    ) -> Result<bool, GuardedWriteError> {
        let event = receipt.get("sandbox_event").cloned();
        let Some(Ok(event)) = event.map(deserialize_from_bson::<SandboxEvent>) else {
            return Ok(false);
        };
        let kind = event.kind == startup_event(agent);
        if !event_named(event.sandbox_id.as_str(), agent.sandbox_id.as_str(), kind) {
            return Ok(false);
        }
        let row = self
            .sandbox_events()
            .find_one(doc! {"_id": event_id(&agent.sandbox_id, event.seq)})
            .session(session)
            .await?;
        let stored = row.as_ref().map(read_event).transpose().map_err(invalid)?;
        Ok(stored_exactly(
            stored.as_ref(),
            &event,
            <SandboxEvent as PartialEq>::eq,
        ))
    }
}

// formal: core — Compare the stored Worktree with the claimed parents, the proof and the receipt. | Typed records and BSON | Also decided by agent_runtime_attachment::rules::tree_proved. | agent_worker_transaction::startup_readback::rules::worktree_kept
fn worktree_stands(
    parents: &StartupHierarchy,
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    receipt: &Document,
) -> Result<bool, GuardedWriteError> {
    let tree = &parents.worktree;
    let proved = tree_proved(
        (&tree.path, &tree.branch, &tree.base_commit),
        (
            &proof.worktree_path,
            &proof.worktree_branch,
            &proof.worktree_base_commit,
        ),
    );
    let same_parents = same_startup_parents(parents, claim);
    let stored = repeats(receipt, "worktree", tree)?;
    Ok(worktree_kept(same_parents, tree.status, proved, stored))
}

// formal: no decision — Borrow the names that an Agent keeps for its whole life.
fn names(agent: &Agent) -> StartupAgent<'_> {
    StartupAgent {
        agent: agent.id.as_str(),
        owner: agent.owner.as_str(),
        created_at: &agent.created_at,
        fingerprint: &agent.creation_fingerprint,
        workspace: agent.workspace_id.as_str(),
        worktree: agent.worktree_id.as_str(),
        sandbox: agent.sandbox_id.as_str(),
    }
}

// formal: blocked — Compare a stored field with the encoding of this value. A missing field is another value. | BSON | Exact BSON equality. | startup_readback::a_receipt_of_another_claim_supersedes_this_one
fn repeats(
    receipt: &Document,
    field: &str,
    value: &impl Serialize,
) -> Result<bool, GuardedWriteError> {
    Ok(receipt.get(field) == Some(&record_bson(value).map_err(invalid)?))
}

// formal: blocked — Name the stored form of a log position. | BSON variants | Only a 64-bit integer is a position. | startup_readback::a_log_position_has_one_stored_form
fn stored_head(stored: Option<&Bson>) -> StoredHead {
    match stored {
        None => StoredHead::Absent,
        Some(Bson::Int64(head)) => StoredHead::Number(*head),
        Some(_) => StoredHead::Other,
    }
}

/// The first command, or nothing when its evidence is damaged.
// formal: blocked — Keep a driver error, and prove nothing with damaged evidence. | MongoDB driver error inside the shared error | One answer for each kind of failure. | startup_readback::damaged_evidence_leaves_a_start_unresolved
pub(super) fn readable<T>(
    read: Result<T, GuardedWriteError>,
) -> Result<Option<T>, GuardedWriteError> {
    match read {
        Ok(read) => Ok(Some(read)),
        Err(GuardedWriteError::Invalid(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

// formal: blocked — Keep a driver error, and report a refused log with its text. | MongoDB driver error inside the shared error | One name for each kind of failure. | startup_readback::a_damaged_log_is_reported
pub fn log_failure(error: TransactionLogError) -> GuardedWriteError {
    match error {
        TransactionLogError::Driver(error) => error.into(),
        TransactionLogError::Domain(error) => invalid(error),
    }
}
