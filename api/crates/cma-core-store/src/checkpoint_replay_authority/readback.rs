//! Find a checkpoint again after its commit had no clear answer, and prove that its writer may still answer.

use layer2_core::{
    agent_ownership::OwnershipToken,
    sandbox::{
        store::{AgentConversationCapacitySettlement, AgentMessageCheckpoint, SandboxStoreError},
        Agent, AgentUpdateOutcome,
    },
    AgentId,
};
use mongodb::{
    bson::{doc, Timestamp},
    options::ReadConcern,
    ClientSession,
};

use super::{replay_at_anchor, require_checkpoint_replay, rules::checkpoint_read_on};
use crate::{
    agent_log_segments::{
        capture::CaptureScope,
        conversation::{
            fence_checkpoint_writer, read_agent_row, rules::answers_replay, ConversationReceipt,
            ReplayAuthority, WriterOwnership,
        },
        log_store::AgentLogs,
        read_format,
        read_observation::ReadPort,
        transaction_scope::{TransactionIdentity, TransactionScope},
        TransactionLogError,
    },
    checkpoint_publication_replay::{
        checkpoint_replay_action, CheckpointReplay, CheckpointReplayAction,
    },
    conversation_capacity_prefix,
    conversation_checkpoint_storage::read as read_checkpoint,
    conversation_pending_approvals::snapshot_session,
    conversation_receipt_replay::readback::LedgerError,
    transaction_terminal::GuardedTerminal as _,
    CoreStore,
};

/// One checkpoint that may be stored already.
#[derive(Clone, Copy)]
pub struct CheckpointReadBack<'a> {
    pub agent: &'a AgentId,
    /// The Agent that the checkpoint leaves. None for a caller that only settles a stored answer.
    pub expected: Option<&'a Agent>,
    pub next: &'a AgentMessageCheckpoint,
    /// The checkpoint only moves a stored one forward.
    pub repair_anchor: bool,
    /// The settlement of a full log.
    pub capacity: Option<&'a AgentConversationCapacitySettlement>,
    /// The rows that were published with the checkpoint.
    pub publication: Option<&'a ConversationReceipt>,
}

impl<'a> CheckpointReadBack<'a> {
    /// What the caller expects of the stored Agent.
    // formal: no decision — Name the expected Agent and the two exceptions of the caller.
    pub fn authority(&self) -> Option<ReplayAuthority<'a>> {
        self.expected.map(|expected| ReplayAuthority {
            expected,
            capacity: self.capacity.is_some(),
            repair_anchor: self.repair_anchor,
        })
    }
}

impl CoreStore {
    /// The stored outcome of a checkpoint at the time of its commit. None when this snapshot does
    /// not hold the checkpoint with everything that belongs to it.
    // formal: core — Compare the Agent, the log format, the published rows and the kept prefix before the stored outcome is the answer. | MongoDB driver and Layer 2 types | Every read belongs to one snapshot. Also decided by agent_log_segments::conversation::rules::answers_replay, checkpoint_publication_replay::checkpoint_replay_action, checkpoint_replay_authority::rules::anchor_reached, checkpoint_replay_authority::rules::checkpoint_answer. | checkpoint_replay_authority::rules::checkpoint_read_on
    pub async fn read_back_checkpoint<A: Sync, P: ReadPort>(
        &self,
        store: AgentLogs<'_, A, P>,
        asked: &CheckpointReadBack<'_>,
        snapshot_time: Timestamp,
        ledger_error: LedgerError,
    ) -> Result<Option<AgentUpdateOutcome>, SandboxStoreError> {
        let next = asked.next;
        let mut session = snapshot_session(store.client, Some(snapshot_time))
            .await
            .map_err(unavailable)?;
        let row = store
            .agents
            .find_one(doc! {"_id": asked.agent.as_str()})
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await
            .map_err(unavailable)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let agent = P::read_agent(&row)?;
        let actual = read_checkpoint(&row)?;
        let authority = asked.authority();
        let stored = actual.as_ref().map(|saved| saved.update_id.as_str());
        let answers = answers_replay(authority.is_some(), stored, next.update_id.as_str());
        if let (true, Some(authority), Some(saved)) = (answers, authority, &actual) {
            require_checkpoint_replay(authority, &agent, &row, saved, next)?;
        }
        if !checkpoint_read_on(read_format(&row)?.is_some(), actual.as_ref() == Some(next)) {
            return Ok(None);
        }
        if let Some(receipt) = asked.publication {
            let action = checkpoint_replay_action(
                actual.as_ref(),
                next,
                CheckpointReplay::Publication,
                PartialEq::eq,
                || Ok::<_, SandboxStoreError>(false),
            )?;
            if action != CheckpointReplayAction::ReadReceipt {
                return Ok(None);
            }
            if !self
                .receipt_is_stored(store, receipt, &mut session, ledger_error)
                .await?
            {
                return Ok(None);
            }
        }
        if let Some(proof) = asked.capacity {
            let action = checkpoint_replay_action(
                actual.as_ref(),
                proof.checkpoint(),
                CheckpointReplay::Capacity {
                    publication_checked: asked.publication.is_some(),
                },
                PartialEq::eq,
                || conversation_capacity_prefix::matches(&row, proof),
            )?;
            match action {
                CheckpointReplayAction::Refuse => return Ok(None),
                CheckpointReplayAction::ReadReceipt => {
                    let receipt = ConversationReceipt {
                        segmented: None,
                        command_dispatch: None,
                        agent: proof.mutation().agent.clone(),
                        logs: proof.checkpoint().outcome.appended.clone(),
                    };
                    if !self
                        .receipt_is_stored(store, &receipt, &mut session, ledger_error)
                        .await?
                    {
                        return Ok(None);
                    }
                }
                CheckpointReplayAction::Qualified => {}
            }
        }
        replay_at_anchor(actual.as_ref(), next, asked.repair_anchor)
    }
}

/// Prove in a transaction of its own that the writer of a stored checkpoint may still answer.
/// Its fence writes are never committed.
// formal: blocked — Start the transaction, compare in it, and abort it after every answer. | Awaited MongoDB driver | Decided by require_current_writer. A start that failed has nothing to abort. | checkpoint_readback::a_writer_is_proved_without_a_commit
pub async fn require_checkpoint_writer<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    ownership: &WriterOwnership<A>,
    writer: (&AgentId, Option<&OwnershipToken>),
    authority: Option<ReplayAuthority<'_>>,
    next: &AgentMessageCheckpoint,
    session: &mut ClientSession,
) -> Result<(), TransactionLogError> {
    let mut scope = TransactionScope::start(session)
        .await
        .map_err(TransactionLogError::Driver)?;
    let proved = require_current_writer(store, ownership, writer, authority, next, &mut scope);
    let proved = proved.await;
    let _ = scope.release().abort_guarded().await;
    proved
}

/// Fence the owner first, then compare the Agent as this transaction sees it.
// formal: blocked — Ask for the same proof as the first write of this checkpoint. | Awaited MongoDB driver | Decided by fence_checkpoint_writer, require_checkpoint_replay and replay_at_anchor. An absent checkpoint or an absent answer is a conflict. | checkpoint_readback::a_writer_is_proved_without_a_commit
async fn require_current_writer<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    ownership: &WriterOwnership<A>,
    (id, owner): (&AgentId, Option<&OwnershipToken>),
    authority: Option<ReplayAuthority<'_>>,
    next: &AgentMessageCheckpoint,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
) -> Result<(), TransactionLogError> {
    fence_checkpoint_writer(store, ownership, id, owner, scope).await?;
    let Some(authority) = authority else {
        return Ok(());
    };
    let row = read_agent_row(store, id, scope).await?;
    let actual = P::read_agent(&row)?;
    let saved = read_checkpoint(&row)?.ok_or(SandboxStoreError::Conflict)?;
    require_checkpoint_replay(authority, &actual, &row, &saved, next)?;
    replay_at_anchor(Some(&saved), next, authority.repair_anchor)?
        .ok_or(SandboxStoreError::Conflict)?;
    Ok(())
}

// formal: no decision — Keep the text of a driver error.
fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
