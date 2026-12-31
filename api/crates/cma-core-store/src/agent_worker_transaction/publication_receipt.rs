//! What one worker publication wrote, and whether a commit without an answer stored it.
use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, AgentLogEntry, Sandbox, SandboxEvent, Worktree,
};
use mongodb::{
    bson::{doc, Document, Timestamp},
    options::ReadConcern,
    ClientSession, Collection,
};

use crate::{
    agent_admission::records::ReusePublication,
    agent_log_reader_rules::pending_worker_key,
    agent_log_reads::transaction_error,
    agent_log_segments::{
        read_observation::ReadPort,
        writer_commit::{rules::stored_exactly, Recorded},
    },
    agent_log_storage::append_readback::CompleteLogReader,
    worktrees::read_worktree,
    CoreStore,
};

pub mod rules;
use rules::{
    agent_confirmed, event_confirmed, log_whole, published_step, recorded_result, tail_reaches,
    worktree_to_confirm, PublishedStep,
};

/// A publication that one transaction recorded on a segmented log.
pub trait WorkPublication: ReusePublication {
    fn key(&self) -> &str;
    fn agent(&self) -> &Agent;
    fn logs(&self) -> &[AgentLogEntry];
}

impl WorkPublication for Recorded {
    // formal: no decision — Return the key of the recorded operation.
    fn key(&self) -> &str {
        &self.operation.key
    }
    // formal: no decision — Return the recorded Agent.
    fn agent(&self) -> &Agent {
        &self.next
    }
    // formal: no decision — Return the recorded entries.
    fn logs(&self) -> &[AgentLogEntry] {
        &self.logs
    }
}

/// Everything that one worker publication wrote, known before its commit.
#[derive(Clone)]
pub struct PublicationReceipt<P = Recorded> {
    pub segmented: Option<P>,
    pub agent: Agent,
    pub worktree: Option<Worktree>,
    pub logs: Vec<AgentLogEntry>,
    pub event: Option<SandboxEvent>,
    pub retirement_woken: bool,
    pub sign_in_sandbox: Option<Sandbox>,
}

impl<P: WorkPublication> PublicationReceipt<P> {
    // formal: core — Recognize an adopted publication by the reserved prefix of its key. | Recorded publication | A publication without a segmented log was not adopted. | agent_log_reader_rules::pending_worker_key
    pub fn pending_adoption(&self) -> bool {
        match &self.segmented {
            Some(recorded) => pending_worker_key(recorded.key()),
            None => false,
        }
    }
}

/// The application's log, its rows and its reader of a Sandbox.
pub struct PublicationRows<'a, S: CompleteLogReader> {
    pub log: &'a S,
    pub core: &'a CoreStore,
    pub read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    pub caller: S::Caller,
}

/// Read a publication back at the time of its unknown commit.
// formal: blocked — Open a snapshot at the commit time and compare the publication in it. | MongoDB driver session | The session reads at exactly the supplied time, and a driver error is unavailable. | publication_receipt::a_whole_publication_is_confirmed_in_one_snapshot
pub async fn confirm_publication<S: CompleteLogReader, P: WorkPublication>(
    rows: &PublicationRows<'_, S>,
    receipt: &PublicationReceipt<P>,
    at: Timestamp,
) -> Result<bool, SandboxStoreError> {
    let mut session = rows
        .log
        .client()
        .start_session()
        .snapshot(true)
        .snapshot_time(at)
        .await
        .map_err(driver)?;
    publication_stands(rows, receipt, &mut session).await
}

// formal: core — Confirm a publication only when each row that it wrote is stored exactly. | MongoDB driver and typed equality | Read the Agent, the Sandbox, the Worktree, the log and the event in this order in one snapshot, and stop at the first difference. Also decided by agent_worker_transaction::publication_receipt::rules::worktree_to_confirm, agent_worker_transaction::publication_receipt::rules::tail_reaches, agent_worker_transaction::publication_receipt::rules::event_confirmed, agent_log_segments::writer_commit::rules::stored_exactly. | agent_worker_transaction::publication_receipt::rules::agent_confirmed
pub async fn publication_stands<S: CompleteLogReader, P: WorkPublication>(
    rows: &PublicationRows<'_, S>,
    receipt: &PublicationReceipt<P>,
    session: &mut ClientSession,
) -> Result<bool, SandboxStoreError> {
    let adopted = receipt.pending_adoption();
    let agent = find(rows.log.agents(), receipt.agent.id.as_str(), session).await?;
    let agent = agent.as_ref().map(S::Reads::read_agent).transpose()?;
    let same = stored_exactly(agent.as_ref(), &receipt.agent, <Agent as PartialEq>::eq);
    if !agent_confirmed(adopted, same) {
        return Ok(false);
    }
    if let Some(expected) = &receipt.sign_in_sandbox {
        let sandbox = find(&rows.core.sandboxes(), expected.id.as_str(), session).await?;
        let sandbox = sandbox.as_ref().map(rows.read_sandbox).transpose()?;
        if !stored_exactly(sandbox.as_ref(), expected, <Sandbox as PartialEq>::eq) {
            return Ok(false);
        }
    }
    if let Some(expected) = worktree_to_confirm(adopted, receipt.worktree.as_ref()) {
        let worktree = find(&rows.core.worktree_rows(), expected.id.as_str(), session).await?;
        let worktree = worktree.as_ref().map(read_worktree).transpose()?;
        if !stored_exactly(worktree.as_ref(), expected, <Worktree as PartialEq>::eq) {
            return Ok(false);
        }
    }
    let tail = receipt.logs.last().map(|entry| entry.seq);
    if !tail_reaches(tail, receipt.agent.conversation.last_seq) {
        return Ok(false);
    }
    let logged = match &receipt.segmented {
        Some(recorded) => record_stands(rows, receipt, recorded, session).await?,
        None => log_stands(rows, receipt, session).await?,
    };
    if !logged {
        return Ok(false);
    }
    let stored = match &receipt.event {
        Some(event) => rows.core.confirm_sandbox_event_in(event, session).await?,
        None => None,
    };
    Ok(event_confirmed(receipt.event.is_some(), stored.is_some()))
}

// formal: core — Ask the recorded publication only when it holds the same Agent and entries as the receipt. | Typed equality | The recorded publication reads its own rows in the same snapshot. | agent_worker_transaction::publication_receipt::rules::recorded_result
async fn record_stands<S: CompleteLogReader, P: WorkPublication>(
    rows: &PublicationRows<'_, S>,
    receipt: &PublicationReceipt<P>,
    recorded: &P,
    session: &mut ClientSession,
) -> Result<bool, SandboxStoreError> {
    let agent = recorded.agent() == &receipt.agent;
    if !recorded_result(agent, recorded.logs() == receipt.logs) {
        return Ok(false);
    }
    recorded.stands(rows.log, session).await
}

// formal: core — Find every published entry in the complete log. | Complete log scan of the application | Scan up to the position of the Agent. Each entry names its own rule. | agent_worker_transaction::publication_receipt::rules::log_whole
async fn log_stands<S: CompleteLogReader, P: WorkPublication>(
    rows: &PublicationRows<'_, S>,
    receipt: &PublicationReceipt<P>,
    session: &mut ClientSession,
) -> Result<bool, SandboxStoreError> {
    let first = receipt.logs.first().map(|entry| entry.seq);
    let mut read = 0;
    let mut visit = |entry: AgentLogEntry| published_entry(&mut read, first, &entry, &receipt.logs);
    let (agent, last) = (&receipt.agent.id, receipt.agent.conversation.last_seq);
    rows.log
        .scan_complete(rows.caller, agent, last, session, &mut visit)
        .await
        .map_err(transaction_error)?;
    Ok(log_whole(read, receipt.logs.len()))
}

// formal: core — Accept the next stored entry only as the next published one. | Agent log entry | Pass the entries before the publication and report a changed one as a sequence conflict. | agent_worker_transaction::publication_receipt::rules::published_step
fn published_entry(
    read: &mut usize,
    first: Option<u64>,
    entry: &AgentLogEntry,
    logs: &[AgentLogEntry],
) -> Result<(), SandboxStoreError> {
    let same = <AgentLogEntry as PartialEq>::eq;
    match published_step(first, entry.seq, entry, logs.get(*read), same) {
        PublishedStep::Earlier => {}
        PublishedStep::Published => *read += 1,
        PublishedStep::Changed => return Err(SandboxStoreError::SequenceConflict),
    }
    Ok(())
}

// formal: blocked — Read one row by its identity in the caller's snapshot. | MongoDB driver and BSON document | The identity is the complete filter, and the read names the snapshot. | publication_receipt::a_whole_publication_is_confirmed_in_one_snapshot
async fn find(
    rows: &Collection<Document>,
    id: &str,
    session: &mut ClientSession,
) -> Result<Option<Document>, SandboxStoreError> {
    rows.find_one(doc! {"_id": id})
        .read_concern(ReadConcern::snapshot())
        .session(session)
        .await
        .map_err(driver)
}

// formal: blocked — Report a driver error as unavailable with its original text. | MongoDB driver error | The text of the source stays readable, and the category is unavailable. | publication_receipt::the_agent_must_be_the_published_one
fn driver(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
