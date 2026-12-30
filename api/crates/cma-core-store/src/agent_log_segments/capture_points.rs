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
    agent_log_reader_rules::{
        bounded_read_bytes, captured_point_matches, point_proof_source, PointProofSource,
    },
    agent_log_storage::captured_source_points,
};
use layer2_core::{
    dependency_diagnostics::response_integrity::Branch,
    ids::AgentId,
    sandbox::{store::SandboxStoreError, AgentLogEntry},
};
use mongodb::{
    bson::{doc, Binary, Document, RawDocumentBuf},
    ClientSession, Collection, Database,
};

pub struct CapturedPointSource<'a> {
    pub agent_id: &'a AgentId,
    pub incarnation: &'a str,
    pub head: &'a Head,
    pub active_leaf_digests: &'a Binary,
}

// formal: open — Bind sorted point reads to original identity, requested sequences and exact leaf evidence.
pub async fn read<P: ReadPort>(
    database: &Database,
    source_rows: &Collection<Document>,
    captured: CapturedPointSource<'_>,
    sequences: &[u64],
    session: &mut ClientSession,
    snapshot: bool,
    mut budget: Option<&mut PreviewBudget<P>>,
) -> Result<Vec<AgentLogEntry>, TransactionLogError> {
    let source = source_rows.clone_with_type::<RawDocumentBuf>();
    let mut read = budget.is_none().then(|| P::find(source.name()));
    let signed = sequences.iter().map(|seq| *seq as i64).collect::<Vec<_>>();
    let filter = doc! {"agent_id":captured.agent_id.as_str(),"seq":{"$in":signed}};
    let query = captured_source_points(&source, filter.clone(), snapshot);
    let mut cursor = if budget.is_none() {
        Some(
            query
                .session(&mut *session)
                .await
                .map_err(TransactionLogError::Driver)?,
        )
    } else {
        None
    };
    let mut preview_rows = PreviewRows::new(source_rows.clone(), filter, 33);
    let mut entries = Vec::with_capacity(sequences.len());
    let mut bytes = 0_usize;
    let mut seal: Option<Seal> = None;
    while let Some(raw) = if let Some(budget) = budget.as_deref_mut() {
        preview_rows.next(session, budget).await?
    } else {
        read.as_mut()
            .ok_or_else(corrupt)?
            .next_in_session(cursor.as_mut().ok_or_else(corrupt)?, session)
            .await
            .map_err(TransactionLogError::Driver)?
    } {
        bytes = bounded_read_bytes(bytes, raw.as_bytes().len(), 4 * 1024 * 1024)
            .ok_or(SandboxStoreError::AgentLogCapacityExceeded)?;
        let entry = read_entry(&Document::try_from(&raw).map_err(|_| corrupt())?)?;
        if !captured_point_matches(
            &entry.agent_id == captured.agent_id,
            entry.seq,
            sequences.get(entries.len()).copied(),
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
        if source == PointProofSource::Active {
            digest::check_leaf(
                captured.active_leaf_digests,
                seq - captured.head.active_start_seq,
                &leaf,
            )?;
        } else {
            if source == PointProofSource::ReadSeal {
                let seal_snapshot = snapshot || budget.is_some();
                seal = Some(
                    containing_from(
                        database,
                        captured.head,
                        seq,
                        session,
                        seal_snapshot,
                        budget.as_deref_mut(),
                    )
                    .await?,
                );
            }
            let seal = seal.as_ref().ok_or_else(corrupt)?;
            digest::check_leaf(&seal.leaf_digests, seq - seal.start_seq, &leaf)?;
        }
        entries.push(entry);
    }
    if entries.len() != sequences.len() {
        Branch::SourcePoints.record();
        return Err(SandboxStoreError::SequenceConflict.into());
    }
    if let Some(budget) = budget {
        budget.check()?;
    }
    if let Some(read) = read.as_mut() {
        read.complete();
    }
    Ok(entries)
}
