//! The current lineage and the finished turn behind one suggestion.
use std::future::Future;

use cma_kit_mongo::snapshot_collection;
use layer2_core::sandbox::{
    store::SandboxStoreError,
    suggestions::{work_from_turn, work_is_current, SuggestionWork, MAX_CONTEXT_EVENTS},
    Agent, AgentLogEntry, AgentLogKind, AgentReadError, Sandbox,
};
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    ClientSession,
};

use super::{
    document,
    rules::{suggestion_signed, ParentFenceRefusal},
    unavailable,
};
use crate::{agent_log_codec::read_entry, agent_log_segments::TransactionLogError, CoreStore};

pub mod rules;

use rules::{
    suggestion_batch_end, suggestion_batch_step, suggestion_lineage_runs,
    suggestion_range_readable, suggestion_read_error, suggestion_row_accepted, suggestion_turn,
    SuggestionTurn,
};

/// Why a suggestion transaction stopped. The caller may retry only a driver error.
#[derive(Debug)]
pub enum ContextError {
    Domain(AgentReadError),
    Driver(mongodb::error::Error),
}

impl ContextError {
    // formal: core — Report the read error, or a driver error as unavailable storage. | suggestions::context::rules::suggestion_read_error
    pub fn into_read_error(self) -> AgentReadError {
        let observed = match self {
            Self::Domain(error) => Ok(error),
            Self::Driver(error) => Err(error),
        };
        suggestion_read_error(observed, unavailable("driver"))
    }
}

impl From<TransactionLogError> for ContextError {
    // formal: blocked — Report a log failure as unavailable storage and keep a driver error unchanged. | Layer 2 store error and MongoDB driver error | The verifier does not see the errors; the test passes both kinds. | suggestion_context::each_failure_keeps_its_kind
    fn from(error: TransactionLogError) -> Self {
        match error {
            TransactionLogError::Domain(error) => Self::Domain(unavailable(error)),
            TransactionLogError::Driver(error) => Self::Driver(error),
        }
    }
}

impl From<ParentFenceRefusal> for ContextError {
    // formal: no decision — Preserve the fixed storage-unavailable boundary error.
    fn from(refusal: ParentFenceRefusal) -> Self {
        Self::Domain(unavailable(refusal))
    }
}

/// What the application reads for a suggestion inside the caller's session.
pub trait SuggestionSource: Sync {
    fn read_agent(&self, row: &Document) -> Result<Agent, SandboxStoreError>;

    /// The error says why the row is not a Sandbox.
    fn read_sandbox(&self, row: &Document) -> Result<Sandbox, String>;

    /// The proved rows of a segmented log, or nothing for a log without segments.
    fn read_segmented(
        &self,
        expected: &Agent,
        after: u64,
        through: u64,
        session: &mut ClientSession,
        snapshot: bool,
    ) -> impl Future<Output = Result<Option<Vec<AgentLogEntry>>, TransactionLogError>> + Send;
}

impl CoreStore {
    /// Read the rows after `after` up to `through`. A range over the event limit gives no rows.
    // formal: core — Refuse a range over the event limit, prefer the proved segments and read the plain rows only for a log without segments. | MongoDB SessionCursor | An error of the segment reader is never replaced by plain rows. | suggestions::context::rules::suggestion_range_readable
    pub async fn suggestion_log(
        &self,
        source: &impl SuggestionSource,
        expected: &Agent,
        after: u64,
        through: u64,
        session: &mut ClientSession,
        snapshot: bool,
    ) -> Result<Vec<AgentLogEntry>, TransactionLogError> {
        if !suggestion_range_readable(after, through, MAX_CONTEXT_EVENTS as u64) {
            return Ok(Vec::new());
        }
        if let Some(entries) = source
            .read_segmented(expected, after, through, session, snapshot)
            .await?
        {
            return Ok(entries);
        }
        let rows = self.agent_log_rows();
        let mut find = rows.find(doc! {
            "agent_id": expected.id.as_str(),
            "seq": {"$gt": suggestion_signed(after), "$lte": suggestion_signed(through)},
        });
        if snapshot {
            find = find.read_concern(ReadConcern::snapshot());
        }
        let mut cursor = find
            .sort(doc! {"seq": 1})
            .limit(MAX_CONTEXT_EVENTS as i64)
            .session(&mut *session)
            .await
            .map_err(TransactionLogError::Driver)?;
        let mut entries = Vec::new();
        while let Some(row) = cursor.next(&mut *session).await {
            let row = row.map_err(TransactionLogError::Driver)?;
            entries.push(read_entry(&row).map_err(TransactionLogError::Domain)?);
        }
        Ok(entries)
    }

    /// The Agent and the Sandbox of a suggestion that is still current.
    // formal: core — Read the Agent, its Sandbox, a newer message and the later rows in this order, and stop at the first missing or not running parent. | MongoDB driver and Layer 2 Agent and Sandbox | The Layer 2 check of the whole suggestion decides last. | suggestions::context::rules::suggestion_lineage_runs
    pub async fn current_suggestion_lineage(
        &self,
        source: &impl SuggestionSource,
        work: &SuggestionWork,
        session: &mut ClientSession,
        snapshot: bool,
    ) -> Result<Option<(Agent, Sandbox)>, ContextError> {
        let agents = snapshot_collection(&self.agents(), snapshot);
        let Some(row) = agents
            .find_one(doc! {"_id": work.agent_id.as_str()})
            .session(&mut *session)
            .await
            .map_err(ContextError::Driver)?
        else {
            return Ok(None);
        };
        let agent = source
            .read_agent(&row)
            .map_err(|error| ContextError::Domain(unavailable(error)))?;
        let sandboxes = snapshot_collection(&self.sandboxes(), snapshot);
        let Some(row) = sandboxes
            .find_one(doc! {"_id": agent.sandbox_id.as_str()})
            .session(&mut *session)
            .await
            .map_err(ContextError::Driver)?
        else {
            return Ok(None);
        };
        let sandbox = source
            .read_sandbox(&row)
            .map_err(|error| ContextError::Domain(unavailable(error)))?;
        let parent = sandbox.runtime.as_ref();
        if !suggestion_lineage_runs(
            agent.conversation.runtime_generation,
            parent.and_then(|runtime| runtime.provision_generation),
        ) {
            return Ok(None);
        }
        let commands = snapshot_collection(&self.command_rows(), snapshot);
        let newer = commands
            .find_one(newer_message_filter(work))
            .session(&mut *session)
            .await
            .map_err(ContextError::Driver)?
            .is_some();
        let tail = self
            .suggestion_log(
                source,
                &agent,
                work.completed_sequence,
                agent.conversation.last_seq,
                session,
                snapshot,
            )
            .await?;
        Ok(work_is_current(work, &agent, &sandbox, &tail, newer).then_some((agent, sandbox)))
    }

    /// Retain the suggestion of a turn that this transaction just finished.
    // formal: core — Select the finished turn of an allowed writer, require the exact appended batch and its stored rows, and insert the suggestion once. | MongoDB driver and Layer 2 suggestion | A log without its proof gives no suggestion and an error; there is no other source. | suggestions::context::rules::suggestion_turn
    pub async fn enqueue_suggestion(
        &self,
        source: &impl SuggestionSource,
        allowed: bool,
        agent: &Agent,
        logs: &[AgentLogEntry],
        session: &mut ClientSession,
    ) -> Result<(), TransactionLogError> {
        let completed = logs.iter().find_map(|entry| match entry.kind {
            AgentLogKind::TurnCompleted { turn_sequence } => Some((turn_sequence, entry.seq)),
            _ => None,
        });
        let Some(turn) = suggestion_turn(allowed, completed, MAX_CONTEXT_EVENTS as u64) else {
            return Ok(());
        };
        if !exact_batch(agent, logs) {
            return Err(SandboxStoreError::SequenceConflict.into());
        }
        let entries = self
            .suggestion_log(source, agent, turn.after, turn.through, session, false)
            .await
            .map_err(|_| outbox_unavailable())?;
        if !stored_batch(logs, &entries, turn) {
            return Err(SandboxStoreError::SequenceConflict.into());
        }
        let Some(row) = self
            .sandboxes()
            .find_one(doc! {"_id": agent.sandbox_id.as_str()})
            .session(&mut *session)
            .await
            .map_err(TransactionLogError::Driver)?
        else {
            return Ok(());
        };
        let sandbox = source
            .read_sandbox(&row)
            .map_err(SandboxStoreError::Corrupt)?;
        let Some(work) = work_from_turn(agent, &sandbox, &entries) else {
            return Ok(());
        };
        let row = document(&work).map_err(|_| outbox_unavailable())?;
        self.suggestion_rows()
            .update_one(doc! {"_id": &work.id}, doc! {"$setOnInsert": row})
            .upsert(true)
            .session(session)
            .await
            .map_err(TransactionLogError::Driver)?;
        Ok(())
    }
}

/// Match any message that the Agent accepted at or after the answer.
// formal: core — Search from the stored coordinate of the answer. | suggestions::rules::suggestion_signed
pub fn newer_message_filter(work: &SuggestionWork) -> Document {
    doc! {
        "agent_id": work.agent_id.as_str(),
        "record.receipt.event_cursor": {"$gte": suggestion_signed(work.scope.answer_sequence)},
        "record.receipt.envelope.command.type": "message",
    }
}

// formal: core — Follow the batch row by row up to the last sequence of its Agent. | suggestions::context::rules::suggestion_batch_step
fn exact_batch(agent: &Agent, logs: &[AgentLogEntry]) -> bool {
    let mut last = None;
    for entry in logs {
        if !suggestion_batch_step(last, entry.seq, entry.agent_id == agent.id) {
            return false;
        }
        last = Some(entry.seq);
    }
    suggestion_batch_end(last, agent.conversation.last_seq)
}

// formal: core — Compare every appended row of the turn with the rows read back in this transaction. | suggestions::context::rules::suggestion_row_accepted
fn stored_batch(logs: &[AgentLogEntry], stored: &[AgentLogEntry], turn: SuggestionTurn) -> bool {
    for entry in logs {
        if !suggestion_row_accepted(entry.seq, turn, stored.contains(entry)) {
            return false;
        }
    }
    true
}

// formal: no decision — Return the fixed error of the suggestion outbox.
fn outbox_unavailable() -> TransactionLogError {
    SandboxStoreError::Unavailable("suggestion outbox unavailable".into()).into()
}
