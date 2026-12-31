//! Bounded capture of original active-tail rows and their latest witness.
use super::{
    active_proof::prepare::rules::{prepared_tail_row, TailEntry, TailOwner},
    corrupt, digest,
    preview_budget::{PreviewBudget, PreviewRows},
    read_observation::{ReadObservation, ReadPort},
    reads::metadata::containing_from,
    Head, Seal, TransactionLogError,
};
use crate::{
    agent_log_codec::read_entry,
    agent_log_reader_rules::{active_tail_complete, bounded_read_bytes, charge_segment_row},
    agent_log_storage::{active_tail_rows, active_tail_source_filter, captured_log_point},
};
use std::future::Future;

pub mod rules;
use layer2_core::sandbox::{Agent, AgentLogEntry, AgentLogKind};
use mongodb::{
    bson::{doc, Binary, Document, RawDocumentBuf},
    ClientSession, Collection, Database, SessionCursor,
};

pub struct ActiveTail {
    pub latest_entry: Option<AgentLogEntry>,
    pub leaves: Binary,
}

// formal: core — Read the original bounded active segment on the caller's session and budget. | MongoDB driver | Ask for one row above the limit and certify the returned tail. | agent_log_segments::capture_tail::rules::preview_count
#[allow(clippy::too_many_arguments)]
pub async fn scan<P: ReadPort>(
    database: &Database,
    source_rows: &Collection<Document>,
    agent: &Agent,
    head: &Head,
    limits: (i64, i64),
    session: &mut ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget<P>>,
) -> Result<ActiveTail, TransactionLogError> {
    let (entry_limit, byte_limit) = limits;
    let source = source_rows.clone_with_type::<RawDocumentBuf>();
    let read = budget.is_none().then(|| P::find(source.name()));
    let query = active_tail_rows(
        &source,
        agent.id.as_str(),
        head.active_start_seq,
        head.last_seq,
        next_position(entry_limit),
        snapshot,
    );
    let cursor = if budget.is_none() {
        Some(
            query
                .session(&mut *session)
                .await
                .map_err(TransactionLogError::Driver)?,
        )
    } else {
        None
    };
    let preview_limit = entry_limit as usize;
    let preview_rows = PreviewRows::new(
        source_rows.clone(),
        active_tail_source_filter(agent.id.as_str(), head.active_start_seq, head.last_seq),
        rules::preview_count(preview_limit).unwrap_or_else(|| preview_limit + 1),
    );
    let mut reader = MongoCaptureTail::<P> {
        database,
        source_rows,
        session,
        snapshot,
        budget,
        read,
        cursor,
        preview_rows,
    };
    collect_active_tail(&mut reader, agent, head, byte_limit).await
}

pub trait CaptureTailRows {
    fn next(
        &mut self,
    ) -> impl Future<Output = Result<Option<RawDocumentBuf>, TransactionLogError>> + Send;
    fn latest(
        &mut self,
        agent: &Agent,
        head: &Head,
        leaves: &Binary,
    ) -> impl Future<Output = Result<AgentLogEntry, TransactionLogError>> + Send;
    fn complete(&mut self) -> Result<(), TransactionLogError>;
}

// formal: core — Validate each original active row, charge exact bytes and resolve the latest point before completing the scan. | Raw BSON, SHA-256 and async cursor | Check each row with prepared_tail_row, charge its bytes and select the latest point with latest_after_scan. | agent_log_reader_rules::active_tail_complete
pub async fn collect_active_tail<R: CaptureTailRows>(
    reader: &mut R,
    agent: &Agent,
    head: &Head,
    byte_limit: i64,
) -> Result<ActiveTail, TransactionLogError> {
    let mut next = head.active_start_seq;
    let mut bytes = 0_i64;
    let mut leaves = Vec::new();
    let mut latest_entry = None;
    while let Some(raw) = reader.next().await? {
        let length = i64::try_from(raw.as_bytes().len()).map_err(|_| corrupt())?;
        bytes = charge_segment_row(bytes, length, byte_limit).ok_or_else(corrupt)?;
        let entry = read_entry(&Document::try_from(&raw).map_err(|_| corrupt())?)?;
        let creation = match &entry.kind {
            AgentLogKind::Created {
                workspace_id,
                worktree_id,
            } => Some((workspace_id.as_str(), worktree_id.as_str())),
            _ => None,
        };
        if !prepared_tail_row(
            TailOwner {
                agent: agent.id.as_str(),
                workspace: agent.workspace_id.as_str(),
                worktree: agent.creation_worktree_id().as_str(),
                last: head.last_seq,
            },
            next,
            TailEntry {
                agent: entry.agent_id.as_str(),
                sequence: entry.seq,
                creation,
            },
        ) {
            return Err(corrupt().into());
        }
        leaves.extend_from_slice(
            &digest::leaf(agent.id.as_str(), &head.incarnation, next, raw.as_bytes()).bytes,
        );
        latest_entry = Some(entry);
        next = next_position(next);
    }
    if !active_tail_complete(next, head.last_seq, bytes, head.active_bytes) {
        return Err(corrupt().into());
    }
    let leaves = digest::binary(leaves);
    let latest_entry = match rules::latest_after_scan(latest_entry, agent.conversation.last_seq) {
        rules::LatestAfterScan::Keep(entry) => entry,
        rules::LatestAfterScan::Read => Some(reader.latest(agent, head, &leaves).await?),
    };
    reader.complete()?;
    Ok(ActiveTail {
        latest_entry,
        leaves,
    })
}

// formal: core — Advance within validated bounds and preserve overflow for invalid direct input. | Caller-supplied Head and entry limit | Keep the original overflow behavior for a direct caller. | agent_log_segments::reads::scan::rules::next_position
fn next_position(position: i64) -> i64 {
    super::reads::scan::rules::next_position(position).unwrap_or_else(|| position + 1)
}

struct MongoCaptureTail<'a, P: ReadPort> {
    database: &'a Database,
    source_rows: &'a Collection<Document>,
    session: &'a mut ClientSession,
    snapshot: bool,
    budget: Option<&'a mut PreviewBudget<P>>,
    read: Option<P::Observation>,
    cursor: Option<SessionCursor<RawDocumentBuf>>,
    preview_rows: PreviewRows,
}

impl<P: ReadPort> CaptureTailRows for MongoCaptureTail<'_, P> {
    // formal: no decision — Advance the original selected cursor or preview on the caller's session.
    async fn next(&mut self) -> Result<Option<RawDocumentBuf>, TransactionLogError> {
        if let Some(budget) = self.budget.as_deref_mut() {
            return self.preview_rows.next(self.session, budget).await;
        }
        self.read
            .as_mut()
            .ok_or_else(corrupt)?
            .next_in_session(self.cursor.as_mut().ok_or_else(corrupt)?, self.session)
            .await
            .map_err(TransactionLogError::Driver)
    }

    // formal: core — Read the original latest point on the same session, snapshot and preview budget. | MongoDB driver | Supply the same handles, snapshot and budget to the latest-row check. | agent_log_segments::capture_tail::rules::latest_anchor
    async fn latest(
        &mut self,
        agent: &Agent,
        head: &Head,
        leaves: &Binary,
    ) -> Result<AgentLogEntry, TransactionLogError> {
        latest(
            self.database,
            self.source_rows,
            agent,
            head,
            leaves,
            self.session,
            self.snapshot,
            self.budget.as_deref_mut(),
        )
        .await
    }

    // formal: no decision — Apply the original preview budget check, then complete the original scan observation.
    fn complete(&mut self) -> Result<(), TransactionLogError> {
        if let Some(budget) = self.budget.as_deref() {
            budget.check()?;
        }
        if let Some(read) = self.read.as_mut() {
            read.complete();
        }
        Ok(())
    }
}

// formal: core — Verify the original latest point using the same snapshot and preview reader. | MongoDB driver | Supply the original handles, position and leaves to the latest-row check. | agent_log_segments::capture_tail::rules::latest_anchor
#[allow(clippy::too_many_arguments)]
pub async fn latest<P: ReadPort>(
    database: &Database,
    source_rows: &Collection<Document>,
    agent: &Agent,
    head: &Head,
    active_leaves: &Binary,
    session: &mut ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget<P>>,
) -> Result<AgentLogEntry, TransactionLogError> {
    let mut reader = MongoLatest::<P> {
        database,
        source_rows,
        session,
        snapshot,
        budget,
        read: None,
    };
    latest_with_reader(
        &mut reader,
        agent.id.as_str(),
        agent.conversation.last_seq,
        head,
        active_leaves,
    )
    .await
}

pub trait LatestReads {
    fn containing_seal(
        &mut self,
        head: &Head,
        position: i64,
    ) -> impl Future<Output = Result<Seal, TransactionLogError>> + Send;
    fn point(
        &mut self,
        agent: &str,
        position: i64,
    ) -> impl Future<Output = Result<RawDocumentBuf, TransactionLogError>> + Send;
    fn complete(&mut self);
}

// formal: core — Verify the exact latest row against its original active or sealed leaf. | Raw BSON, SHA-256 and async read port | Select the active or sealed leaf with latest_anchor and compare the exact row bytes with it. | agent_log_segments::capture_tail::rules::latest_identity
pub async fn latest_with_reader<R: LatestReads>(
    reader: &mut R,
    agent: &str,
    expected: u64,
    head: &Head,
    active_leaves: &Binary,
) -> Result<AgentLogEntry, TransactionLogError> {
    let seal;
    let (position, leaves, first) = match rules::latest_anchor(head.last_seq, head.active_start_seq)
    {
        rules::LatestAnchor::Active { position, first } => (position, active_leaves, first),
        rules::LatestAnchor::Sealed(position) => {
            seal = reader.containing_seal(head, position).await?;
            (position, &seal.leaf_digests, seal.start_seq)
        }
    };
    let raw = reader.point(agent, position).await?;
    if bounded_read_bytes(0, raw.as_bytes().len(), 16 * 1024 * 1024).is_none() {
        return Err(corrupt().into());
    }
    let entry = read_entry(&Document::try_from(&raw).map_err(|_| corrupt())?)?;
    if !rules::latest_identity(agent, entry.agent_id.as_str(), expected, entry.seq) {
        return Err(corrupt().into());
    }
    let offset =
        super::reads::scan::rules::leaf_offset(position, first).unwrap_or_else(|| position - first);
    digest::check_leaf(
        leaves,
        offset,
        &digest::leaf(agent, &head.incarnation, position, raw.as_bytes()),
    )?;
    reader.complete();
    Ok(entry)
}

struct MongoLatest<'a, P: ReadPort> {
    database: &'a Database,
    source_rows: &'a Collection<Document>,
    session: &'a mut ClientSession,
    snapshot: bool,
    budget: Option<&'a mut PreviewBudget<P>>,
    read: Option<P::Observation>,
}

impl<P: ReadPort> LatestReads for MongoLatest<'_, P> {
    // formal: core — Read the exact containing Seal with the original session and budget. | MongoDB driver | Select the seal by its range and check both of its neighbors. | agent_log_segments::reads::metadata::seals::containing_neighbors
    async fn containing_seal(
        &mut self,
        head: &Head,
        position: i64,
    ) -> Result<Seal, TransactionLogError> {
        containing_from(
            self.database,
            head,
            position,
            self.session,
            self.snapshot || self.budget.is_some(),
            self.budget.as_deref_mut(),
        )
        .await
    }

    // formal: core — Return the original BSON point and measure its size before validation. | MongoDB driver | Read the exact Agent and position and report an absent row as corrupt. | agent_log_storage::publication_read_plan::captured_point
    async fn point(
        &mut self,
        agent: &str,
        position: i64,
    ) -> Result<RawDocumentBuf, TransactionLogError> {
        let source = self.source_rows.clone_with_type::<RawDocumentBuf>();
        self.read = self.budget.is_none().then(|| P::find(source.name()));
        let raw = if let Some(budget) = self.budget.as_deref_mut() {
            budget
                .raw(
                    self.source_rows,
                    doc! {"agent_id":agent,"seq":position},
                    None,
                    self.session,
                )
                .await?
                .ok_or_else(corrupt)?
        } else {
            captured_log_point(&source, agent, position, self.snapshot)
                .session(&mut *self.session)
                .await
                .map_err(TransactionLogError::Driver)?
                .ok_or_else(corrupt)?
        };
        if let Some(read) = self.read.as_mut() {
            read.document(raw.as_bytes().len());
        }
        Ok(raw)
    }

    // formal: no decision — Complete the original point observation where it was opened.
    fn complete(&mut self) {
        if let Some(read) = self.read.as_mut() {
            read.complete();
        }
    }
}
