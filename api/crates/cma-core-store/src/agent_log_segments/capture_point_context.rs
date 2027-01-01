//! Revalidate the original aggregate and log head before reading captured points.

use super::{
    capture_points::{self, CapturedPointSource},
    corrupt, read_format,
    read_observation::ReadPort,
    reads::metadata,
    Head, TransactionLogError,
};
use crate::agent_log_storage::agent_log_document;
use futures_util::future::BoxFuture;
use layer2_core::{
    dependency_diagnostics::response_integrity::Branch,
    sandbox::{store::SandboxStoreError, Agent, AgentLogEntry},
};
use mongodb::{
    bson::{doc, Binary, Document},
    ClientSession, Collection, Database,
};
use std::sync::atomic::AtomicBool;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use super::preview_budget::PreviewBudget;

pub struct PointContext<'a> {
    pub agent: &'a Agent,
    pub incarnation: &'a str,
    pub head: &'a Head,
    pub leaves: &'a Binary,
    pub format: PointFormat,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointFormat {
    Legacy,
    Segmented,
}

pub trait LegacyPointContext: Sync {
    fn prove_legacy<'a>(
        &'a self,
        agent: &'a Agent,
        row: &'a Document,
        session: &'a mut ClientSession,
        snapshot: bool,
    ) -> BoxFuture<'a, Result<bool, SandboxStoreError>>;
}

#[allow(clippy::too_many_arguments)]
// formal: core — Revalidate the original aggregate and captured head in the same context before reading positions. | Same-session MongoDB reads and Layer 2 Agent aggregate | Require the equal Agent aggregate, then the original legacy proof or the full equal Head, before reading the captured points. | agent_log_segments::active_proof::readback::compare_heads
pub async fn read<P: ReadPort>(
    database: &Database,
    agents: &Collection<Document>,
    source_rows: &Collection<Document>,
    index_cache: &AtomicBool,
    legacy: &impl LegacyPointContext,
    captured: PointContext<'_>,
    sequences: &[u64],
    session: &mut ClientSession,
    snapshot: bool,
    mut budget: Option<&mut PreviewBudget<P>>,
) -> Result<Vec<AgentLogEntry>, TransactionLogError> {
    // A transaction can see its own writes. Reject an aggregate/head changed
    // since capture even while the exclusive transaction stamp still matches.
    let row = if let Some(budget) = budget.as_deref_mut() {
        budget
            .document(
                agents,
                doc! {"_id":captured.agent.id.as_str()},
                None,
                session,
            )
            .await?
            .ok_or_else(corrupt)?
    } else {
        agent_log_document(agents, captured.agent.id.as_str(), snapshot)
            .session(&mut *session)
            .await
            .map_err(TransactionLogError::Driver)?
            .ok_or_else(corrupt)?
    };
    if !P::read_agent(&row)?.eq(captured.agent) {
        Branch::Snapshot.record();
        return Err(SandboxStoreError::SequenceConflict.into());
    }
    match captured.format {
        PointFormat::Legacy => {
            if read_format(&row)?.is_some() {
                return Err(corrupt().into());
            }
            legacy
                .prove_legacy(captured.agent, &row, session, snapshot)
                .await?;
        }
        PointFormat::Segmented => {
            let use_snapshot = snapshot || budget.is_some();
            let head = metadata::read_head_inner::<P>(
                database,
                Some(index_cache),
                &row,
                session,
                use_snapshot,
                None,
                budget.as_deref_mut(),
                None,
            )
            .await?;
            if !super::active_proof::same_head(captured.head, &head) {
                Branch::Snapshot.record();
                return Err(SandboxStoreError::SequenceConflict.into());
            }
        }
    }
    capture_points::read::<P>(
        database,
        source_rows,
        CapturedPointSource {
            agent_id: &captured.agent.id,
            incarnation: captured.incarnation,
            head: captured.head,
            active_leaf_digests: captured.leaves,
        },
        sequences,
        session,
        snapshot,
        budget,
    )
    .await
}
