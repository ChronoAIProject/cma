//! Bounded capture of original active-tail rows and their latest witness.
use super::{
    corrupt, digest,
    preview_budget::{PreviewBudget, PreviewRows},
    read_observation::{ReadObservation, ReadPort},
    reads::metadata::containing_from,
    Head, TransactionLogError,
};
use crate::{
    agent_log_codec::read_entry,
    agent_log_reader_rules::{
        active_tail_complete, captured_point_matches, charge_segment_row, creation_lineage,
        source_row, SourceRow,
    },
    agent_log_storage::{active_tail_rows, active_tail_source_filter, captured_log_point},
};
use layer2_core::sandbox::{Agent, AgentLogEntry, AgentLogKind};
use mongodb::{
    bson::{doc, Binary, Document, RawDocumentBuf},
    ClientSession, Collection, Database,
};

pub struct ActiveTail {
    pub latest_entry: Option<AgentLogEntry>,
    pub leaves: Binary,
}

// formal: open — Preserve exact source order, lineage, completeness, byte limits and latest witness.
#[allow(clippy::too_many_arguments)]
pub async fn scan<P: ReadPort>(
    database: &Database,
    source_rows: &Collection<Document>,
    agent: &Agent,
    head: &Head,
    limits: (i64, i64),
    session: &mut ClientSession,
    snapshot: bool,
    mut budget: Option<&mut PreviewBudget<P>>,
) -> Result<ActiveTail, TransactionLogError> {
    let (entry_limit, byte_limit) = limits;
    let source = source_rows.clone_with_type::<RawDocumentBuf>();
    let mut read = budget.is_none().then(|| P::find(source.name()));
    let query = active_tail_rows(
        &source,
        agent.id.as_str(),
        head.active_start_seq,
        head.last_seq,
        entry_limit + 1,
        snapshot,
    );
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
    let mut preview_rows = PreviewRows::new(
        source_rows.clone(),
        active_tail_source_filter(agent.id.as_str(), head.active_start_seq, head.last_seq),
        entry_limit as usize + 1,
    );
    let mut next = head.active_start_seq;
    let mut bytes = 0_i64;
    let mut leaves = Vec::new();
    let mut latest_entry = None;
    while let Some(raw) = if let Some(budget) = budget.as_deref_mut() {
        preview_rows.next(session, budget).await?
    } else {
        read.as_mut()
            .ok_or_else(corrupt)?
            .next_in_session(cursor.as_mut().ok_or_else(corrupt)?, session)
            .await
            .map_err(TransactionLogError::Driver)?
    } {
        let length = i64::try_from(raw.as_bytes().len()).map_err(|_| corrupt())?;
        bytes = charge_segment_row(bytes, length, byte_limit).ok_or_else(corrupt)?;
        let entry = read_entry(&Document::try_from(&raw).map_err(|_| corrupt())?)?;
        if source_row(
            entry.agent_id == agent.id,
            i64::try_from(entry.seq).ok(),
            next,
            head.last_seq,
            matches!(entry.kind, AgentLogKind::Created { .. }),
        ) != SourceRow::Accepted
        {
            return Err(corrupt().into());
        }
        if let AgentLogKind::Created {
            workspace_id,
            worktree_id,
        } = &entry.kind
        {
            if !creation_lineage(
                entry.seq,
                workspace_id.as_str(),
                worktree_id.as_str(),
                agent.workspace_id.as_str(),
                agent.creation_worktree_id().as_str(),
            ) {
                return Err(corrupt().into());
            }
        }
        leaves.extend_from_slice(
            &digest::leaf(agent.id.as_str(), &head.incarnation, next, raw.as_bytes()).bytes,
        );
        latest_entry = Some(entry);
        next += 1;
    }
    if !active_tail_complete(next, head.last_seq, bytes, head.active_bytes) {
        return Err(corrupt().into());
    }
    let leaves = digest::binary(leaves);
    if latest_entry.is_none() && agent.conversation.last_seq > 0 {
        latest_entry = Some(
            latest(
                database,
                source_rows,
                agent,
                head,
                &leaves,
                session,
                snapshot,
                budget.as_deref_mut(),
            )
            .await?,
        );
    }
    if let Some(budget) = budget {
        budget.check()?;
    }
    if let Some(read) = read.as_mut() {
        read.complete();
    }
    Ok(ActiveTail {
        latest_entry,
        leaves,
    })
}

// formal: open — Verify the exact latest row against its containing seal or active certificate.
#[allow(clippy::too_many_arguments)]
pub async fn latest<P: ReadPort>(
    database: &Database,
    source_rows: &Collection<Document>,
    agent: &Agent,
    head: &Head,
    active_leaves: &Binary,
    session: &mut ClientSession,
    snapshot: bool,
    mut budget: Option<&mut PreviewBudget<P>>,
) -> Result<AgentLogEntry, TransactionLogError> {
    let seq = head.last_seq;
    let seal = if seq >= head.active_start_seq {
        None
    } else {
        let seal_snapshot = snapshot || budget.is_some();
        Some(
            containing_from(
                database,
                head,
                seq,
                session,
                seal_snapshot,
                budget.as_deref_mut(),
            )
            .await?,
        )
    };
    let source = source_rows.clone_with_type::<RawDocumentBuf>();
    let mut read = budget.is_none().then(|| P::find(source.name()));
    let raw = if let Some(budget) = budget {
        budget
            .raw(
                source_rows,
                doc! {"agent_id":agent.id.as_str(),"seq":seq},
                None,
                session,
            )
            .await?
            .ok_or_else(corrupt)?
    } else {
        captured_log_point(&source, agent.id.as_str(), seq, snapshot)
            .session(session)
            .await
            .map_err(TransactionLogError::Driver)?
            .ok_or_else(corrupt)?
    };
    if let Some(read) = read.as_mut() {
        read.document(raw.as_bytes().len());
    }
    if raw.as_bytes().len() > 16 * 1024 * 1024 {
        return Err(corrupt().into());
    }
    let entry = read_entry(&Document::try_from(&raw).map_err(|_| corrupt())?)?;
    if !captured_point_matches(
        entry.agent_id == agent.id,
        entry.seq,
        Some(agent.conversation.last_seq),
    ) {
        return Err(corrupt().into());
    }
    let (leaves, start) = seal
        .as_ref()
        .map_or((active_leaves, head.active_start_seq), |seal| {
            (&seal.leaf_digests, seal.start_seq)
        });
    digest::check_leaf(
        leaves,
        seq - start,
        &digest::leaf(agent.id.as_str(), &head.incarnation, seq, raw.as_bytes()),
    )?;
    if let Some(read) = read.as_mut() {
        read.complete();
    }
    Ok(entry)
}
