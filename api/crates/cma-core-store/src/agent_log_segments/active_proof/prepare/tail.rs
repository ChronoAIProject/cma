use super::rules::{prepared_tail_row, TailEntry, TailOwner};
use crate::{
    agent_log_codec::read_entry,
    agent_log_reader_rules::active_tail_complete,
    agent_log_segments::{
        corrupt, digest, reads::scan::charge_row, Head, TransactionLogError, MAX_BYTES,
    },
    agent_log_storage::segment_source_rows,
};
use cma_kit_mongo::majority_collection;
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind};
use mongodb::{
    bson::{Binary, Document, RawDocumentBuf},
    ClientSession, Database, SessionCursor,
};
use std::future::Future;

/// Original BSON rows from the prepared Agent's active segment.
pub trait TailRows {
    fn next(
        &mut self,
    ) -> impl Future<Output = Result<Option<RawDocumentBuf>, TransactionLogError>> + Send;
}

pub(super) struct MongoTailRows<'a> {
    pub(super) cursor: SessionCursor<RawDocumentBuf>,
    pub(super) session: &'a mut ClientSession,
}

// formal: core — Read the caller's exact active range and certify its original rows. | MongoDB driver | Keep the original source query and session and pass each untouched BSON row into the certificate scan. | agent_log_reader_rules::active_tail_complete
pub(super) async fn scan_database(
    database: &Database,
    agent: &Agent,
    head: &Head,
    session: &mut ClientSession,
) -> Result<Binary, TransactionLogError> {
    let source = majority_collection::<RawDocumentBuf>(database, "agent_log");
    let cursor = segment_source_rows(
        &source,
        agent.id.as_str(),
        head.active_start_seq,
        head.last_seq,
        false,
    )
    .session(&mut *session)
    .await
    .map_err(TransactionLogError::Driver)?;
    let mut rows = MongoTailRows { cursor, session };
    collect_leaves(&mut rows, agent, head).await
}

impl TailRows for MongoTailRows<'_> {
    // formal: no decision — Forward the caller's session and the cursor's original BSON result.
    async fn next(&mut self) -> Result<Option<RawDocumentBuf>, TransactionLogError> {
        self.cursor
            .next(&mut *self.session)
            .await
            .transpose()
            .map_err(TransactionLogError::Driver)
    }
}

// formal: core — Bind one decoded active row to its Agent, position and creation lineage. | Layer 2 log entry | Read the creation fields of the original event and report any other row as corrupt. | agent_log_segments::active_proof::prepare::rules::prepared_tail_row
pub(in crate::agent_log_segments) fn check_tail_row(
    agent: &Agent,
    last: i64,
    next: i64,
    entry: &AgentLogEntry,
) -> Result<(), SandboxStoreError> {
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
            last,
        },
        next,
        TailEntry {
            agent: entry.agent_id.as_str(),
            sequence: entry.seq,
            creation,
        },
    ) {
        return Err(corrupt());
    }
    Ok(())
}

// formal: core — Return the leaves only of a complete active tail with its exact byte count. | BSON and MongoDB cursor | Charge each row before decoding, check its custody and hash its raw bytes. Each check names its own rule. | agent_log_reader_rules::active_tail_complete
pub async fn collect_leaves(
    rows: &mut impl TailRows,
    agent: &Agent,
    head: &Head,
) -> Result<Binary, TransactionLogError> {
    let mut next = head.active_start_seq;
    let mut bytes = 0_i64;
    let mut leaves = Vec::new();
    while let Some(raw) = rows.next().await? {
        bytes = charge_row(bytes, &raw, MAX_BYTES)?;
        let entry = read_entry(&Document::try_from(&raw).map_err(|_| corrupt())?)?;
        check_tail_row(agent, head.last_seq, next, &entry)?;
        leaves.extend_from_slice(
            &digest::leaf(agent.id.as_str(), &head.incarnation, next, raw.as_bytes()).bytes,
        );
        next += 1;
    }
    if !active_tail_complete(next, head.last_seq, bytes, head.active_bytes) {
        return Err(corrupt().into());
    }
    Ok(digest::binary(leaves))
}
