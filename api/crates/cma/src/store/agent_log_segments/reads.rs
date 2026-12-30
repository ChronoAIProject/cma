use cma_core_store::agent_log_reader_rules::{authorized_end, needs_active_proof};
pub(in crate::store) use cma_core_store::agent_log_segments::reads::LogRange;
pub(super) use cma_core_store::agent_log_segments::reads::PrefetchedTail;
use cma_core_store::agent_log_segments::reads::{self, visit_range_from};
use layer2_core::sandbox::{store::SandboxStoreError, AgentLogEntry};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Database,
};

use super::{corrupt, read_format, source_keys::CmaReadPort, Head};
use crate::store::{
    agent_log_integrity::TransactionLogError,
    sandbox_mongo::MongoSandboxStore,
    task_audit::{measure_evidence_read, EvidenceRead},
};

type Result<T> = std::result::Result<T, TransactionLogError>;

pub(in crate::store) async fn verify_terminal_seal(
    store: &MongoSandboxStore,
    head: &Head,
    session: &mut ClientSession,
) -> Result<()> {
    if head.active_ordinal > 0 {
        metadata::seal_at(store, head, head.active_ordinal - 1, session, true)
            .await?
            .precedes(head)?;
    }
    Ok(())
}

pub(super) mod metadata;
pub(in crate::store) use metadata::read_head;
pub(super) use metadata::{
    containing, preview_containing, preview_head, preview_seal_at, read_export_head,
    read_head_with_prefetched, seal_at, PrefetchedHead,
};

/// Validate all requested rows even when the caller has filled its projected
/// byte budget. Corruption in an undelivered source row must not be truncation.
pub(in crate::store) async fn visit_range<F>(
    store: &MongoSandboxStore,
    head: &Head,
    range: LogRange,
    session: &mut ClientSession,
    snapshot: bool,
    visit: F,
) -> Result<()>
where
    F: FnMut(AgentLogEntry) -> std::result::Result<(), SandboxStoreError> + Send,
{
    let end = authorized_end(range.after, range.through, range.limit);
    let leaves = if needs_active_proof(
        store.active_log_proofs,
        range.after,
        end,
        head.active_start_seq as u64,
    ) {
        let query = crate::store::stale_turns::find_with_proof_budget(
            &store.agents,
            doc! {"_id":&head.agent_id},
            session,
            snapshot,
        );
        let row = measure_evidence_read(EvidenceRead::Agent, query)
            .await
            .map_err(TransactionLogError::Driver)?
            .ok_or_else(corrupt)?;
        let agent = crate::store::agents::read_agent(&row)?;
        if read_format(&row)? != Some((head.incarnation.as_str(), head.revision))
            || agent.conversation.last_seq != head.last_seq as u64
        {
            return Err(corrupt().into());
        }
        super::active_proof::read(store, head, agent.revision, session, snapshot).await?
    } else {
        None
    };
    visit_range_from::<CmaReadPort, _>(
        &database(store),
        Some(&store.source_keys_index_verified),
        head,
        range,
        session,
        snapshot,
        leaves.as_ref(),
        None,
        None,
        false,
        visit,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn visit_range_with_agent<F>(
    store: &MongoSandboxStore,
    head: &Head,
    agent_row: &Document,
    prefetched: PrefetchedTail,
    range: LogRange,
    session: &mut ClientSession,
    snapshot: bool,
    visit: F,
) -> Result<()>
where
    F: FnMut(AgentLogEntry) -> std::result::Result<(), SandboxStoreError> + Send,
{
    let end = authorized_end(range.after, range.through, range.limit);
    let leaves = if needs_active_proof(
        store.active_log_proofs,
        range.after,
        end,
        head.active_start_seq as u64,
    ) {
        let agent = crate::store::agents::read_agent(agent_row)?;
        if agent.id.as_str() != head.agent_id
            || read_format(agent_row)? != Some((head.incarnation.as_str(), head.revision))
            || agent.conversation.last_seq != head.last_seq as u64
        {
            return Err(corrupt().into());
        }
        match prefetched.active_proof {
            Some(row) => super::active_proof::decode_optional(row, head, agent.revision)?,
            None => {
                super::active_proof::read(store, head, agent.revision, session, snapshot).await?
            }
        }
    } else {
        None
    };
    visit_range_from::<CmaReadPort, _>(
        &database(store),
        Some(&store.source_keys_index_verified),
        head,
        range,
        session,
        snapshot,
        leaves.as_ref(),
        prefetched.prev_seal,
        prefetched.witness,
        prefetched.source_keys_proved,
        visit,
    )
    .await
}

fn database(store: &MongoSandboxStore) -> Database {
    store.client.database(&store.agent_log.namespace().db)
}

pub(in crate::store) async fn retained_turn(
    db: &Database,
    aggregate: &Document,
    turn: u64,
    session: &mut ClientSession,
) -> Result<bool> {
    reads::retained_turn::<CmaReadPort>(db, aggregate, turn, session).await
}
