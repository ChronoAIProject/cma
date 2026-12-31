//! Resume a bounded structural audit of an otherwise dormant legacy Agent.
use super::*;
use crate::store::{
    agent_capacity_recovery::source::envelope_filter,
    agent_log_segments::read_format,
    agents::read_agent,
    sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome},
    transaction_terminal::GuardedTerminal as _,
};
use cma_core_store::agent_log_reader_rules::{
    bounded_read_bytes, creation_lineage, inactivity_page_fits, inactivity_position_current,
    inactivity_progress_valid, InactivityProgressShape,
};
pub(in crate::store) use cma_core_store::agent_log_storage::inactivity::Preparation;
use cma_core_store::agent_log_storage::inactivity::{
    decode_progress, encode_progress, inactivity_page_rows, inactivity_page_sizes,
    inactivity_point_size, invalid, Progress, PROGRESS_FIELD,
};
use cma_core_store::connection_recovery_activity;
use layer2_core::sandbox::SandboxAgentLogActivity;
use mongodb::ClientSession;

mod projection;
mod tip;
use projection::{row_bytes, sequence};
const PAGE_BYTES: usize = 4 * 1024 * 1024;

fn start_progress(agent: &Agent, integrity: Option<[u8; HASH_BYTES]>) -> Progress {
    Progress {
        revision: agent.revision,
        head: agent.conversation.last_seq,
        lineage: history_identity(agent),
        through: 0,
        bytes: 0,
        tail_hash: [0; HASH_BYTES],
        state: Preparation::Pending,
        integrity,
    }
}

fn read_progress(agent: &Agent, row: &Document) -> Result<Option<Progress>, SandboxStoreError> {
    let Some(proof) = decode_progress(row)? else {
        return Ok(None);
    };
    if !inactivity_progress_valid(
        &InactivityProgressShape {
            revision: proof.revision,
            head: proof.head,
            through: proof.through,
            bytes: proof.bytes,
            lineage_matches: proof.lineage == history_identity(agent),
            zero_tail: proof.tail_hash == [0; HASH_BYTES],
            certified: proof.state == Preparation::Certified,
        },
        (agent.revision, agent.conversation.last_seq),
        (PHYSICAL_AGENT_LOG_ENTRIES, PHYSICAL_AGENT_LOG_BYTES),
    ) {
        return Err(invalid());
    }
    Ok((inactivity_position_current(
        (proof.revision, proof.head),
        (agent.revision, agent.conversation.last_seq),
    ) && proof.integrity == integrity_tag(row)?)
    .then_some(proof))
}

pub(in crate::store) enum Proof {
    Missing,
    Preparing,
    ByteLimit,
    AggregateBytes,
    Latest(SandboxAgentLogActivity),
}

pub(in crate::store) async fn current(
    store: &MongoSandboxStore,
    agent: &Agent,
    bytes_left: &mut usize,
    session: &mut ClientSession,
) -> Result<Proof, TransactionLogError> {
    let row = legacy_row(store, agent, session).await?;
    let Some(progress) = read_progress(agent, &row)? else {
        return Ok(Proof::Missing);
    };
    match progress.state {
        Preparation::Pending => return Ok(Proof::Preparing),
        Preparation::ByteLimit => return Ok(Proof::ByteLimit),
        Preparation::Certified => {}
    }
    tip::require_tip(store, agent, session).await?;
    // The structural audit pins the exact content as well as the position.
    // The same revision may still have locally damaged persisted BSON.
    let Some(entry) = anchor(
        store,
        agent,
        progress.through,
        progress.tail_hash,
        bytes_left,
        session,
    )
    .await?
    else {
        return Ok(Proof::AggregateBytes);
    };
    Ok(Proof::Latest(connection_recovery_activity::project_head(
        &entry,
        connection_recovery_activity::activity_time(&row, agent, &entry),
    )))
}

/// Each sweep may commit one page. A new Agent revision or head restarts the
/// audit. The write fence also conflicts with an append during the page.
pub(in crate::store) async fn advance(
    store: &MongoSandboxStore,
    agent: &Agent,
) -> Result<Preparation, TransactionLogError> {
    let mut session = store
        .client
        .start_session()
        .await
        .map_err(TransactionLogError::Driver)?;
    start_transaction(&mut session)
        .await
        .map_err(TransactionLogError::Driver)?;
    let result = advance_in_transaction(store, agent, &mut session).await;
    match result {
        Ok(state) => match commit_transaction(&mut session).await {
            CommitOutcome::Committed => Ok(state),
            _ => Err(SandboxStoreError::Conflict.into()),
        },
        Err(error) => {
            let _ = session.abort_guarded().await;
            Err(error)
        }
    }
}

async fn advance_in_transaction(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<Preparation, TransactionLogError> {
    let row = legacy_row(store, agent, session).await?;
    if agent.conversation.last_seq == 0 || agent.conversation.last_seq > PHYSICAL_AGENT_LOG_ENTRIES
    {
        return Err(invalid().into());
    }
    let mut progress = if let Some(progress) = read_progress(agent, &row)? {
        if progress.state != Preparation::Pending {
            return Ok(progress.state);
        }
        // Each page has a separate allowance for its prior anchor, so two
        // consecutive large rows can each use a full page and make progress.
        let mut anchor_bytes = PAGE_BYTES;
        anchor(
            store,
            agent,
            progress.through,
            progress.tail_hash,
            &mut anchor_bytes,
            session,
        )
        .await?
        .ok_or_else(invalid)?;
        progress
    } else {
        let mut progress = start_progress(agent, integrity_tag(&row)?);
        if !validate_existing_integrity(store, agent, &row, session).await? {
            progress.state = Preparation::ByteLimit;
            return persist(store, agent, &row, progress, session).await;
        }
        progress
    };
    tip::require_tip(store, agent, session).await?;
    let sizes = page_sizes(
        store,
        agent,
        (progress.through > 0).then_some(progress.through),
        session,
    )
    .await?;
    if sizes.first().is_some_and(|size| *size > PAGE_BYTES) {
        progress.state = Preparation::ByteLimit;
        return persist(store, agent, &row, progress, session).await;
    }
    let mut remaining = PAGE_BYTES;
    let sizes: Vec<_> = sizes
        .into_iter()
        .take_while(|size| {
            if let Some(left) = remaining.checked_sub(*size) {
                remaining = left;
                true
            } else {
                false
            }
        })
        .collect();
    if !inactivity_page_fits(progress.through, sizes.len() as u64, progress.head) {
        return Err(invalid().into());
    }
    read_page(store, agent, &mut progress, &sizes, session).await?;
    if progress.through == progress.head {
        progress.state = Preparation::Certified;
    }
    persist(store, agent, &row, progress, session).await
}

async fn validate_existing_integrity(
    store: &MongoSandboxStore,
    agent: &Agent,
    row: &Document,
    session: &mut ClientSession,
) -> Result<bool, TransactionLogError> {
    let Some(integrity) = parse_integrity(row)? else {
        return Ok(true);
    };
    if integrity.head_seq > 0
        && point_size(store, agent, integrity.head_seq, session).await? > PAGE_BYTES
    {
        return Ok(false);
    }
    proof::read_only_summary(store, agent, row, session, false).await?;
    Ok(true)
}

async fn persist(
    store: &MongoSandboxStore,
    agent: &Agent,
    row: &Document,
    progress: Progress,
    session: &mut ClientSession,
) -> Result<Preparation, TransactionLogError> {
    let value = encode_progress(&progress)?;
    let result = store
        .agents
        .update_one(
            envelope_filter(agent, row)?,
            doc! { "$set": { PROGRESS_FIELD: value } },
        )
        .session(session)
        .await
        .map_err(TransactionLogError::Driver)?;
    if result.matched_count != 1 {
        return Err(SandboxStoreError::Conflict.into());
    }
    Ok(progress.state)
}

fn integrity_tag(row: &Document) -> Result<Option<[u8; HASH_BYTES]>, SandboxStoreError> {
    row.get(INTEGRITY_FIELD)
        .map(|value| {
            mongodb::bson::serialize_to_vec(&doc! { "integrity": value.clone() })
                .map(|bytes| hash_raw(&bytes))
                .map_err(|_| invalid())
        })
        .transpose()
}

async fn legacy_row(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<Document, TransactionLogError> {
    let row = store
        .agents
        .find_one(doc! { "_id": agent.id.as_str() })
        .session(session)
        .await
        .map_err(TransactionLogError::Driver)?
        .ok_or(SandboxStoreError::NotFound)?;
    if read_agent(&row)? != *agent || read_format(&row)?.is_some() {
        return Err(SandboxStoreError::Conflict.into());
    }
    Ok(row)
}

// Return only scalar metadata to enforce the aggregate byte budget before
// loading any bodies. Raw BSON below is used solely for the existing hash.
async fn page_sizes(
    store: &MongoSandboxStore,
    agent: &Agent,
    after: Option<u64>,
    session: &mut ClientSession,
) -> Result<Vec<usize>, TransactionLogError> {
    let bound = after
        .map(|after| signed(after, "inactivity sequence"))
        .transpose()
        .map_err(SandboxStoreError::Corrupt)?;
    let mut cursor =
        inactivity_page_sizes(&store.agent_log, agent.id.as_str(), bound, &mut *session)
            .await
            .map_err(TransactionLogError::Driver)?;
    let mut result = Vec::new();
    let mut expected = after.unwrap_or(0);
    while cursor
        .advance(session)
        .await
        .map_err(TransactionLogError::Driver)?
    {
        let row = cursor
            .deserialize_current()
            .map_err(TransactionLogError::Driver)?;
        expected += 1;
        if sequence(&row) != Some(expected) {
            return Err(invalid().into());
        }
        result.push(row_bytes(&row)?);
    }
    Ok(result)
}

async fn anchor(
    store: &MongoSandboxStore,
    agent: &Agent,
    seq: u64,
    expected: [u8; HASH_BYTES],
    bytes_left: &mut usize,
    session: &mut ClientSession,
) -> Result<Option<AgentLogEntry>, TransactionLogError> {
    let size = point_size(store, agent, seq, session).await?;
    let Some(remaining) = bytes_left.checked_sub(size) else {
        return Ok(None);
    };
    let (entry, hash, actual_size) = read_raw(store, agent, seq, session).await?;
    if actual_size != size || hash != expected {
        return Err(invalid().into());
    }
    *bytes_left = remaining;
    Ok(Some(entry))
}

async fn point_size(
    store: &MongoSandboxStore,
    agent: &Agent,
    seq: u64,
    session: &mut ClientSession,
) -> Result<usize, TransactionLogError> {
    let mut cursor = inactivity_point_size(
        &store.agent_log,
        &log_id(&agent.id, seq),
        agent.id.as_str(),
        &mut *session,
    )
    .await
    .map_err(TransactionLogError::Driver)?;
    if !cursor
        .advance(session)
        .await
        .map_err(TransactionLogError::Driver)?
    {
        return Err(invalid().into());
    }
    Ok(row_bytes(
        &cursor
            .deserialize_current()
            .map_err(TransactionLogError::Driver)?,
    )?)
}

async fn read_page(
    store: &MongoSandboxStore,
    agent: &Agent,
    progress: &mut Progress,
    sizes: &[usize],
    session: &mut ClientSession,
) -> Result<(), TransactionLogError> {
    let first = signed(progress.through + 1, "inactivity page start")
        .map_err(SandboxStoreError::Corrupt)?;
    let last = signed(progress.through + sizes.len() as u64, "inactivity page end")
        .map_err(SandboxStoreError::Corrupt)?;
    let source = store.agent_log.clone_with_type::<RawDocumentBuf>();
    let mut cursor = inactivity_page_rows(&source, agent.id.as_str(), first, last)
        .session(&mut *session)
        .await
        .map_err(TransactionLogError::Driver)?;
    for size in sizes {
        if !cursor
            .advance(session)
            .await
            .map_err(TransactionLogError::Driver)?
        {
            return Err(invalid().into());
        }
        let raw = cursor.current();
        if raw.as_bytes().len() != *size {
            return Err(invalid().into());
        }
        let entry = decode(raw, agent, progress.through + 1)?;
        progress.through = entry.seq;
        progress.tail_hash = hash_raw(raw.as_bytes());
        progress.bytes = bounded_read_bytes(progress.bytes, *size, PHYSICAL_AGENT_LOG_BYTES)
            .ok_or_else(invalid)?;
    }
    Ok(())
}

async fn read_raw(
    store: &MongoSandboxStore,
    agent: &Agent,
    seq: u64,
    session: &mut ClientSession,
) -> Result<(AgentLogEntry, [u8; HASH_BYTES], usize), TransactionLogError> {
    let raw = store
        .agent_log
        .clone_with_type::<RawDocumentBuf>()
        .find_one(doc! { "_id": log_id(&agent.id, seq), "agent_id": agent.id.as_str() })
        .session(session)
        .await
        .map_err(TransactionLogError::Driver)?
        .ok_or_else(invalid)?;
    let entry = decode(&raw, agent, seq)?;
    Ok((entry, hash_raw(raw.as_bytes()), raw.as_bytes().len()))
}

fn decode(
    raw: &mongodb::bson::RawDocument,
    agent: &Agent,
    seq: u64,
) -> Result<AgentLogEntry, SandboxStoreError> {
    let document = Document::try_from(raw).map_err(|_| invalid())?;
    let entry = read_entry(&document)?;
    if entry.seq != seq
        || entry.agent_id != agent.id
        || matches!(&entry.kind, layer2_core::sandbox::AgentLogKind::Created { workspace_id, worktree_id }
            if !creation_lineage(seq, workspace_id.as_str(), worktree_id.as_str(),
                agent.workspace_id.as_str(), agent.creation_worktree_id().as_str()))
    {
        return Err(invalid());
    }
    Ok(entry)
}

#[cfg(test)]
mod tests;
