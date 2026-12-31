//! Bounded reads of captured original source points.
use super::{
    corrupt, digest,
    preview_budget::{PreviewBudget, PreviewRows},
    read_observation::{ReadObservation, ReadPort},
    reads::metadata::containing_from,
    Head, Seal, TransactionLogError,
};
use crate::{
    agent_log_codec::read_entry,
    agent_log_reader_rules::{bounded_read_bytes, point_proof_source, PointProofSource},
    agent_log_storage::captured_source_points,
};
use layer2_core::{
    dependency_diagnostics::response_integrity::Branch,
    ids::AgentId,
    sandbox::{store::SandboxStoreError, AgentLogEntry},
};
use mongodb::{
    bson::{doc, Binary, Document, RawDocumentBuf},
    ClientSession, Collection, Database, SessionCursor,
};
use std::future::Future;

pub mod rules;

pub struct CapturedPointSource<'a> {
    pub agent_id: &'a AgentId,
    pub incarnation: &'a str,
    pub head: &'a Head,
    pub active_leaf_digests: &'a Binary,
}

// formal: core — Open the original sorted cursor on the caller's session and preview budget. | MongoDB driver | Request the exact sequences and check every returned row. | agent_log_segments::capture_points::rules::captured_sequence
pub async fn read<P: ReadPort>(
    database: &Database,
    source_rows: &Collection<Document>,
    captured: CapturedPointSource<'_>,
    sequences: &[u64],
    session: &mut ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget<P>>,
) -> Result<Vec<AgentLogEntry>, TransactionLogError> {
    let source = source_rows.clone_with_type::<RawDocumentBuf>();
    let read = budget.is_none().then(|| P::find(source.name()));
    let signed = sequences.iter().map(|seq| *seq as i64).collect::<Vec<_>>();
    let filter = doc! {"agent_id":captured.agent_id.as_str(),"seq":{"$in":signed}};
    let query = captured_source_points(&source, filter.clone(), snapshot);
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
    let mut reader = MongoPoints::<P> {
        database,
        session,
        snapshot,
        budget,
        read,
        cursor,
        preview_rows: PreviewRows::new(source_rows.clone(), filter, 33),
    };
    collect_points(&mut reader, captured, sequences).await
}

pub trait CapturedPointRows {
    fn next(
        &mut self,
    ) -> impl Future<Output = Result<Option<RawDocumentBuf>, TransactionLogError>> + Send;
    fn seal(
        &mut self,
        head: &Head,
        position: i64,
    ) -> impl Future<Output = Result<Seal, TransactionLogError>> + Send;
    fn complete(&mut self) -> Result<(), TransactionLogError>;
}

// formal: core — Validate each requested row and original proof leaf before completing the exact result. | Raw BSON, SHA-256 and async cursor | Bound each row, check its leaf at the proved offset and require complete_points at the end. | agent_log_segments::capture_points::rules::captured_sequence
pub async fn collect_points<R: CapturedPointRows>(
    reader: &mut R,
    captured: CapturedPointSource<'_>,
    sequences: &[u64],
) -> Result<Vec<AgentLogEntry>, TransactionLogError> {
    let mut entries = Vec::with_capacity(sequences.len());
    let mut bytes = 0_usize;
    let mut seal: Option<Seal> = None;
    while let Some(raw) = reader.next().await? {
        bytes = bounded_read_bytes(bytes, raw.as_bytes().len(), 4 * 1024 * 1024)
            .ok_or(SandboxStoreError::AgentLogCapacityExceeded)?;
        let entry = read_entry(&Document::try_from(&raw).map_err(|_| corrupt())?)?;
        if !rules::captured_sequence(
            captured.agent_id.as_str(),
            entry.agent_id.as_str(),
            sequences,
            entries.len(),
            entry.seq,
        ) {
            Branch::SourcePoints.record();
            return Err(SandboxStoreError::SequenceConflict.into());
        }
        let seq = entry.seq as i64;
        let leaf = digest::leaf(
            captured.agent_id.as_str(),
            captured.incarnation,
            seq,
            raw.as_bytes(),
        );
        let source = point_proof_source(
            seq,
            captured.head.active_start_seq,
            seal.as_ref().map(|s| (s.start_seq, s.end_seq)),
        );
        let (leaves, first) = match source {
            PointProofSource::Active => {
                (captured.active_leaf_digests, captured.head.active_start_seq)
            }
            PointProofSource::ReadSeal => {
                let loaded = seal.insert(reader.seal(captured.head, seq).await?);
                (&loaded.leaf_digests, loaded.start_seq)
            }
            PointProofSource::CachedSeal => {
                let cached = seal.as_ref().ok_or_else(corrupt)?;
                (&cached.leaf_digests, cached.start_seq)
            }
        };
        let offset =
            super::reads::scan::rules::leaf_offset(seq, first).unwrap_or_else(|| seq - first);
        digest::check_leaf(leaves, offset, &leaf)?;
        entries.push(entry);
    }
    if !rules::complete_points(sequences.len(), entries.len()) {
        Branch::SourcePoints.record();
        return Err(SandboxStoreError::SequenceConflict.into());
    }
    reader.complete()?;
    Ok(entries)
}

struct MongoPoints<'a, P: ReadPort> {
    database: &'a Database,
    session: &'a mut ClientSession,
    snapshot: bool,
    budget: Option<&'a mut PreviewBudget<P>>,
    read: Option<P::Observation>,
    cursor: Option<SessionCursor<RawDocumentBuf>>,
    preview_rows: PreviewRows,
}

impl<P: ReadPort> CapturedPointRows for MongoPoints<'_, P> {
    // formal: no decision — Advance the selected original cursor on the caller's session.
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

    // formal: core — Read the containing Seal on the original snapshot or preview scope. | MongoDB driver | Select the seal by its range and check both of its neighbors. | agent_log_segments::reads::metadata::seals::containing_neighbors
    async fn seal(&mut self, head: &Head, position: i64) -> Result<Seal, TransactionLogError> {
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

    // formal: no decision — Apply the original preview budget check, then complete the original observation.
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
