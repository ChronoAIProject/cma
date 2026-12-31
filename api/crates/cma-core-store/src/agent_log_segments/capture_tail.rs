//! Bounded capture of original active-tail rows and their latest witness.
use super::{
    active_proof::prepare::tail::check_tail_row,
    capture_points::rules::{capture_source, CaptureSource},
    corrupt, digest,
    preview_budget::{PreviewBudget, PreviewRows},
    read_observation::{ReadObservation, ReadPort},
    reads::{
        metadata::containing_from,
        scan::{advance, charge_row},
    },
    Head, Seal, TransactionLogError,
};
use crate::{
    agent_log_codec::read_entry,
    agent_log_reader_rules::{active_tail_complete, bounded_read_bytes},
    agent_log_storage::{active_tail_rows, active_tail_source_filter, captured_log_point},
};
use std::future::Future;

pub mod rules;
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry};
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
        advance(entry_limit),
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

// formal: core — Return only a complete active tail with its exact byte count. | Raw BSON, SHA-256 and async cursor | Charge and check each row, then resolve the latest entry before completing the scan. Each of these steps names its own rule. | agent_log_reader_rules::active_tail_complete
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
        bytes = charge_row(bytes, &raw, byte_limit)?;
        let entry = read_entry(&Document::try_from(&raw).map_err(|_| corrupt())?)?;
        check_tail_row(agent, head.last_seq, next, &entry)?;
        leaves.extend_from_slice(
            &digest::leaf(agent.id.as_str(), &head.incarnation, next, raw.as_bytes()).bytes,
        );
        latest_entry = Some(entry);
        next = advance(next);
    }
    if !active_tail_complete(next, head.last_seq, bytes, head.active_bytes) {
        return Err(corrupt().into());
    }
    let leaves = digest::binary(leaves);
    let latest_entry = latest_entry_after(reader, agent, head, &leaves, latest_entry).await?;
    reader.complete()?;
    Ok(ActiveTail {
        latest_entry,
        leaves,
    })
}

// formal: core — Take the latest entry from the scan or from its own certified point. | Async read port | Read the point only when the scan saw no row of a log that has one. | agent_log_segments::capture_tail::rules::latest_after_scan
async fn latest_entry_after<R: CaptureTailRows>(
    reader: &mut R,
    agent: &Agent,
    head: &Head,
    leaves: &Binary,
    scanned: Option<AgentLogEntry>,
) -> Result<Option<AgentLogEntry>, TransactionLogError> {
    match rules::latest_after_scan(scanned, agent.conversation.last_seq) {
        rules::LatestAfterScan::Keep(entry) => Ok(entry),
        rules::LatestAfterScan::Read => Ok(Some(reader.latest(agent, head, leaves).await?)),
    }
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
    // formal: core — Advance the preview when there is a budget, otherwise the opened cursor. | MongoDB driver | Keep the caller's session and report a source without either as corrupt. | agent_log_segments::capture_points::rules::capture_source
    async fn next(&mut self) -> Result<Option<RawDocumentBuf>, TransactionLogError> {
        let cursor = self.read.as_mut().zip(self.cursor.as_mut());
        match capture_source(self.budget.as_deref_mut(), cursor) {
            CaptureSource::Preview(budget) => self.preview_rows.next(self.session, budget).await,
            CaptureSource::Cursor((read, cursor)) => read
                .next_in_session(cursor, self.session)
                .await
                .map_err(TransactionLogError::Driver),
            CaptureSource::Missing => Err(corrupt().into()),
        }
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

    // formal: core — Finish the source that was scanned. | Preview budget and read observation | Check the budget of a preview; otherwise complete the original observation, which exists only without a budget. | agent_log_segments::capture_points::rules::capture_source
    fn complete(&mut self) -> Result<(), TransactionLogError> {
        match capture_source(self.budget.as_deref(), self.read.as_mut()) {
            CaptureSource::Preview(budget) => budget.check()?,
            CaptureSource::Cursor(read) => read.complete(),
            CaptureSource::Missing => {}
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

// formal: core — Return only the row at the captured position of this Agent. | Raw BSON, SHA-256 and async read port | Select its leaves, bound its size and compare its leaf. Each of these steps names its own rule. | agent_log_segments::capture_tail::rules::latest_identity
pub async fn latest_with_reader<R: LatestReads>(
    reader: &mut R,
    agent: &str,
    expected: u64,
    head: &Head,
    active_leaves: &Binary,
) -> Result<AgentLogEntry, TransactionLogError> {
    let mut seal = None;
    let (position, leaves, first) = latest_leaves(reader, head, active_leaves, &mut seal).await?;
    let raw = reader.point(agent, position).await?;
    check_point_size(&raw)?;
    let entry = read_entry(&Document::try_from(&raw).map_err(|_| corrupt())?)?;
    if !rules::latest_identity(agent, entry.agent_id.as_str(), expected, entry.seq) {
        return Err(corrupt().into());
    }
    digest::check_leaf_at(
        leaves,
        first,
        position,
        &digest::leaf(agent, &head.incarnation, position, raw.as_bytes()),
    )?;
    reader.complete();
    Ok(entry)
}

// formal: core — Select the leaves that certify the latest position. | Async read port | Use the active leaves, or the leaves of the seal that contains it. | agent_log_segments::capture_tail::rules::latest_anchor
async fn latest_leaves<'a, R: LatestReads>(
    reader: &mut R,
    head: &Head,
    active_leaves: &'a Binary,
    seal: &'a mut Option<Seal>,
) -> Result<(i64, &'a Binary, i64), TransactionLogError> {
    match rules::latest_anchor(head.last_seq, head.active_start_seq) {
        rules::LatestAnchor::Active { position, first } => Ok((position, active_leaves, first)),
        rules::LatestAnchor::Sealed(position) => {
            let seal = seal.insert(reader.containing_seal(head, position).await?);
            Ok((position, &seal.leaf_digests, seal.start_seq))
        }
    }
}

// formal: core — Bound the latest row before decoding it. | Raw BSON | Report a larger row as corrupt. | agent_log_reader_rules::bounded_read_bytes
fn check_point_size(raw: &RawDocumentBuf) -> Result<(), SandboxStoreError> {
    if bounded_read_bytes(0, raw.as_bytes().len(), 16 * 1024 * 1024).is_none() {
        return Err(corrupt());
    }
    Ok(())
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

    // formal: core — Complete the point observation where it was opened. | Read observation | It exists only for a point that was read without a budget. | agent_log_segments::capture_points::rules::capture_source
    fn complete(&mut self) {
        let budget = self.budget.as_deref();
        if let CaptureSource::Cursor(read) = capture_source(budget, self.read.as_mut()) {
            read.complete();
        }
    }
}
