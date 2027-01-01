//! Resume a bounded structural audit of an otherwise dormant legacy Agent.
use super::{
    decode_progress, encode_progress, inactivity_page_rows, inactivity_page_sizes,
    inactivity_point_size, invalid, require_tip, row_bytes, sequence, Preparation, Progress,
    PROGRESS_FIELD,
};
use crate::agent_log_segments::log_store::AgentLogs;
use crate::transaction_terminal::publication::commit_transaction;
use crate::transaction_terminal::publication::start_transaction;
use crate::transaction_terminal::GuardedTerminal as _;
use crate::{
    agent_log_codec::{log_id, read_entry},
    agent_log_reader_rules::{bounded_read_bytes, inactivity_page_fits},
    agent_log_segments::{
        audit::rules::commit_confirmed, read_format, read_observation::ReadPort,
        writer_plan::PHYSICAL_AGENT_LOG_ENTRIES, TransactionLogError,
    },
    agent_log_storage::{
        legacy_append::MAX_AGENT_LOG_DOCUMENT_BYTES,
        legacy_proof::{
            read::check_creation_in,
            read_only_summary,
            rules::{agent_unchanged, unchanged_legacy},
        },
        metadata::{hash_raw, history_identity},
        parse_integrity,
        scan_options::PHYSICAL_AGENT_LOG_BYTES,
        INTEGRITY_FIELD, INTEGRITY_HASH_BYTES as HASH_BYTES,
    },
    agent_stop_evidence::rules::required_value,
};
use cma_kit_mongo::signed;
use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, AgentLogEntry, SandboxAgentLogActivity,
};
use mongodb::{
    bson::{doc, Document, RawDocument, RawDocumentBuf},
    ClientSession,
};

#[doc(hidden)]
pub mod rules;
use rules::{
    activity_proof, anchor_allowance, audit_page, audit_start, audit_step, audited_position,
    audited_row, finishes_audit, measured_row, next_size_row, page_interval, permits_audit,
    progress_saved, reads_stored_proof, resumes_audit, stored_audit_valid, ActivityProof,
    AuditPage, AuditState, AuditStep, StoredAudit,
};

const PAGE_BYTES: usize = 4 * 1024 * 1024;

type Digest = [u8; HASH_BYTES];

/// Name the last activity that the application reads from this head.
pub type HeadActivity = fn(&Document, &Agent, &AgentLogEntry) -> SandboxAgentLogActivity;

/// The filter that matches only this unchanged Agent row.
pub type EnvelopeFilter = fn(&Agent, &Document) -> Result<Document, SandboxStoreError>;

// formal: core — Start at zero with the identity of the observed Agent. | SHA-2 | Digest the history of the same Agent and keep the caller's proof. Also decided by agent_log_storage::metadata::rules::history_digest_input. | agent_log_storage::inactivity::audit::rules::audit_start
pub fn start_progress(agent: &Agent, integrity: Option<Digest>) -> Progress {
    let start = audit_start((agent.revision, agent.conversation.last_seq));
    Progress {
        revision: start.revision,
        head: start.head,
        lineage: history_identity(agent),
        through: start.through,
        bytes: start.bytes,
        tail_hash: start.tail,
        state: start.state,
        integrity,
    }
}

// formal: no decision — Name the stored state beside its progress.
fn with_state(progress: Progress) -> (Progress, AuditState) {
    let state = progress.state;
    (progress, state)
}

// formal: core — Refuse damaged progress and resume only that of this revision, head and stored proof. | BSON and SHA-2 | Check the shape before the position, and digest the stored proof only for a current position. | agent_log_storage::inactivity::audit::rules::resumes_audit
pub fn read_progress(agent: &Agent, row: &Document) -> Result<Option<Progress>, SandboxStoreError> {
    let Some(proof) = decode_progress(row)? else {
        return Ok(None);
    };
    let current = (agent.revision, agent.conversation.last_seq);
    if !stored_audit_valid(
        &StoredAudit {
            revision: proof.revision,
            head: proof.head,
            through: proof.through,
            bytes: proof.bytes,
            lineage: &proof.lineage,
            tail: &proof.tail_hash,
            state: proof.state,
        },
        &history_identity(agent),
        current,
        (PHYSICAL_AGENT_LOG_ENTRIES, PHYSICAL_AGENT_LOG_BYTES),
    ) {
        return Err(invalid());
    }
    let resumed = resumes_audit(
        (proof.revision, proof.head),
        current,
        proof.integrity.as_ref(),
        || integrity_tag(row),
    )?;
    Ok(resumed.then_some(proof))
}

pub enum Proof {
    Missing,
    Preparing,
    ByteLimit,
    AggregateBytes,
    Latest(SandboxAgentLogActivity),
}

// formal: core — Answer only from a certified audit of the unchanged Agent. | MongoDB driver and the application's activity clock | Check the tip before the last audited row is measured, downloaded and compared again. | agent_log_storage::inactivity::audit::rules::activity_proof
pub async fn current<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    bytes_left: &mut usize,
    session: &mut ClientSession,
    activity: HeadActivity,
) -> Result<Proof, TransactionLogError> {
    let row = legacy_row(store, agent, session).await?;
    let progress = match activity_proof(read_progress(agent, &row)?.map(with_state)) {
        ActivityProof::Missing => return Ok(Proof::Missing),
        ActivityProof::Preparing => return Ok(Proof::Preparing),
        ActivityProof::ByteLimit => return Ok(Proof::ByteLimit),
        ActivityProof::Read(progress) => progress,
    };
    let (agent_id, head) = (agent.id.as_str(), agent.conversation.last_seq);
    require_tip(store.agent_log, agent_id, head, session).await?;
    // The structural audit pins the exact content as well as the position.
    // The same revision may still have locally damaged persisted BSON.
    let entry = anchor(store, agent, &progress, bytes_left, session).await?;
    Ok(entry.map_or(Proof::AggregateBytes, |entry| {
        Proof::Latest(activity(&row, agent, &entry))
    }))
}

/// Each sweep may commit one page. A new Agent revision or head restarts the
/// audit. The write fence also conflicts with an append during the page.
// formal: core — Report the page only after an acknowledged commit. | MongoDB transaction | Abort the whole transaction for a refused page and keep its error; any other commit result is a conflict. | agent_log_segments::audit::rules::commit_confirmed
pub async fn advance<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    unchanged: EnvelopeFilter,
) -> Result<Preparation, TransactionLogError> {
    let mut session = store
        .client
        .start_session()
        .await
        .map_err(TransactionLogError::Driver)?;
    start_transaction(&mut session)
        .await
        .map_err(TransactionLogError::Driver)?;
    match advance_in_transaction(store, agent, unchanged, &mut session).await {
        Ok(state) => {
            if commit_confirmed(&commit_transaction(&mut session).await) {
                Ok(state)
            } else {
                Err(SandboxStoreError::Conflict.into())
            }
        }
        Err(error) => {
            let _ = session.abort_guarded().await;
            Err(error)
        }
    }
}

// formal: core — Audit the longest measured run that fits one page after the last audited row. | MongoDB driver | Return a finished audit unchanged, check the previous anchor or the stored proof first, and save the progress with the Agent row. | agent_log_storage::inactivity::audit::rules::audit_page
async fn advance_in_transaction<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    unchanged: EnvelopeFilter,
    session: &mut ClientSession,
) -> Result<Preparation, TransactionLogError> {
    let row = legacy_row(store, agent, session).await?;
    let (agent_id, head) = (agent.id.as_str(), agent.conversation.last_seq);
    if !permits_audit(head, PHYSICAL_AGENT_LOG_ENTRIES) {
        return Err(invalid().into());
    }
    let mut progress = match audit_step(read_progress(agent, &row)?.map(with_state)) {
        AuditStep::Finished(progress) => return Ok(progress.state),
        AuditStep::Resume(progress) => {
            // Each page has a separate allowance for its prior anchor, so two
            // consecutive large rows can each use a full page and make progress.
            let mut anchor_bytes = PAGE_BYTES;
            anchor(store, agent, &progress, &mut anchor_bytes, session)
                .await?
                .ok_or_else(invalid)?;
            progress
        }
        AuditStep::Start => {
            let mut progress = start_progress(agent, integrity_tag(&row)?);
            if !validate_existing_integrity(store, agent, &row, session).await? {
                progress.state = Preparation::ByteLimit;
                return persist(store, agent, (&row, unchanged), progress, session).await;
            }
            progress
        }
    };
    require_tip(store.agent_log, agent_id, head, session).await?;
    let after = audited_position(progress.through);
    let sizes = page_sizes(store, agent, after, session).await?;
    let rows = match audit_page(&sizes, PAGE_BYTES) {
        AuditPage::Rows(rows) => rows,
        AuditPage::TooLarge => {
            progress.state = Preparation::ByteLimit;
            return persist(store, agent, (&row, unchanged), progress, session).await;
        }
    };
    if !inactivity_page_fits(progress.through, rows as u64, progress.head) {
        return Err(invalid().into());
    }
    read_page(store, agent, &mut progress, &sizes[..rows], session).await?;
    if finishes_audit(progress.through, progress.head) {
        progress.state = Preparation::Certified;
    }
    persist(store, agent, (&row, unchanged), progress, session).await
}

// formal: core — Verify a stored proof only when its last row fits one page. | BSON and the shared legacy proof | Measure the last row before the proof downloads it. | agent_log_storage::inactivity::audit::rules::reads_stored_proof
async fn validate_existing_integrity<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    row: &Document,
    session: &mut ClientSession,
) -> Result<bool, TransactionLogError> {
    let Some(integrity) = parse_integrity(row)? else {
        return Ok(true);
    };
    let tail_size = match audited_position(integrity.head_seq) {
        Some(head) => Some(point_size(store, agent, head, session).await?),
        None => None,
    };
    if !reads_stored_proof(tail_size, PAGE_BYTES) {
        return Ok(false);
    }
    read_only_summary(store, agent, row, session, false).await?;
    Ok(true)
}

// formal: core — Save the progress only on the unchanged Agent row. | BSON and MongoDB driver | Encode the original progress field and report any other match count as a conflict. | agent_log_storage::inactivity::audit::rules::progress_saved
async fn persist<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    (row, unchanged): (&Document, EnvelopeFilter),
    progress: Progress,
    session: &mut ClientSession,
) -> Result<Preparation, TransactionLogError> {
    let value = encode_progress(&progress)?;
    let result = store
        .agents
        .update_one(
            unchanged(agent, row)?,
            doc! { "$set": { PROGRESS_FIELD: value } },
        )
        .session(session)
        .await
        .map_err(TransactionLogError::Driver)?;
    if !progress_saved(result.matched_count) {
        return Err(SandboxStoreError::Conflict.into());
    }
    Ok(progress.state)
}

// formal: no decision — Digest the stored proof under its original key; an absent proof has no digest.
pub fn integrity_tag(row: &Document) -> Result<Option<Digest>, SandboxStoreError> {
    row.get(INTEGRITY_FIELD)
        .map(|value| {
            mongodb::bson::serialize_to_vec(&doc! { "integrity": value.clone() })
                .map(|bytes| hash_raw(&bytes))
                .map_err(|_| invalid())
        })
        .transpose()
}

// formal: core — Accept only the unchanged Agent of a legacy log. | MongoDB driver and Layer 2 equality | Compare the complete stored Agent before its format is read. Also decided by agent_log_storage::legacy_proof::rules::agent_unchanged. | agent_log_storage::legacy_proof::rules::unchanged_legacy
async fn legacy_row<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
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
    let stored = P::read_agent(&row)?;
    let unchanged = agent_unchanged(&stored, agent, <Agent as PartialEq>::eq);
    let format = if unchanged { read_format(&row)? } else { None };
    if !unchanged_legacy(unchanged, format.as_ref()) {
        return Err(SandboxStoreError::Conflict.into());
    }
    Ok(row)
}

// Return only scalar metadata to enforce the aggregate byte budget before
// loading any bodies. Raw BSON below is used solely for the existing hash.
// formal: core — Measure consecutive rows after the last audited one. | MongoDB driver and BSON | Refuse the first gap before its size is read. | agent_log_storage::inactivity::audit::rules::next_size_row
pub async fn page_sizes<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    after: Option<u64>,
    session: &mut ClientSession,
) -> Result<Vec<usize>, TransactionLogError> {
    let bound = after
        .map(|after| signed(after, "inactivity sequence"))
        .transpose()
        .map_err(SandboxStoreError::Corrupt)?;
    let mut cursor =
        inactivity_page_sizes(store.agent_log, agent.id.as_str(), bound, &mut *session)
            .await
            .map_err(TransactionLogError::Driver)?;
    let mut result = Vec::new();
    let mut previous = after.unwrap_or(0);
    while cursor
        .advance(session)
        .await
        .map_err(TransactionLogError::Driver)?
    {
        let row = cursor
            .deserialize_current()
            .map_err(TransactionLogError::Driver)?;
        previous = next_size_row(previous, sequence(&row)).ok_or_else(invalid)?;
        result.push(row_bytes(&row, MAX_AGENT_LOG_DOCUMENT_BYTES)?);
    }
    Ok(result)
}

// formal: core — Download the last audited row only within the allowance and compare it again. | MongoDB driver, BSON and SHA-2 | Charge the measured size only after the row matches its size and digest. | agent_log_storage::inactivity::audit::rules::measured_row
async fn anchor<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    progress: &Progress,
    bytes_left: &mut usize,
    session: &mut ClientSession,
) -> Result<Option<AgentLogEntry>, TransactionLogError> {
    let size = point_size(store, agent, progress.through, session).await?;
    let Some(remaining) = anchor_allowance(*bytes_left, size) else {
        return Ok(None);
    };
    let (entry, digest, actual_size) = read_raw(store, agent, progress.through, session).await?;
    let digests = Some((&digest, &progress.tail_hash));
    if !measured_row(actual_size, size, digests, <Digest as PartialEq>::eq) {
        return Err(invalid().into());
    }
    *bytes_left = remaining;
    Ok(Some(entry))
}

// formal: core — Measure one named row of the supported version. | MongoDB driver and BSON | A missing row has no version and gets the same refusal. | agent_log_storage::inactivity::rules::metadata_schema_matches
pub async fn point_size<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    seq: u64,
    session: &mut ClientSession,
) -> Result<usize, TransactionLogError> {
    let mut cursor = inactivity_point_size(
        store.agent_log,
        &log_id(&agent.id, seq),
        agent.id.as_str(),
        &mut *session,
    )
    .await
    .map_err(TransactionLogError::Driver)?;
    let found = cursor
        .advance(session)
        .await
        .map_err(TransactionLogError::Driver)?;
    let row = if found {
        cursor
            .deserialize_current()
            .map_err(TransactionLogError::Driver)?
    } else {
        Document::new() // It has no version, so the size check refuses it.
    };
    Ok(row_bytes(&row, MAX_AGENT_LOG_DOCUMENT_BYTES)?)
}

// formal: core — Read exactly the measured rows after the last audited one. | MongoDB driver, BSON and SHA-2 | Refuse a missing or resized row, then advance the position, digest and bytes together. | agent_log_storage::inactivity::audit::rules::page_interval
async fn read_page<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    progress: &mut Progress,
    sizes: &[usize],
    session: &mut ClientSession,
) -> Result<(), TransactionLogError> {
    let (first, last) = page_interval(progress.through, sizes.len() as u64).ok_or_else(invalid)?;
    let first = signed(first, "inactivity page start").map_err(SandboxStoreError::Corrupt)?;
    let last = signed(last, "inactivity page end").map_err(SandboxStoreError::Corrupt)?;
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
        if !measured_row(raw.as_bytes().len(), *size, None, <Digest as PartialEq>::eq) {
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

// formal: core — Read one named row with its digest and encoded length. | MongoDB driver | An absent row is refused like one of another Agent or position. A present row is decided by agent_log_storage::inactivity::audit::rules::audited_row. | agent_stop_evidence::rules::required_value
async fn read_raw<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    seq: u64,
    session: &mut ClientSession,
) -> Result<(AgentLogEntry, Digest, usize), TransactionLogError> {
    let raw = store
        .agent_log
        .clone_with_type::<RawDocumentBuf>()
        .find_one(doc! { "_id": log_id(&agent.id, seq), "agent_id": agent.id.as_str() })
        .session(session)
        .await
        .map_err(TransactionLogError::Driver)?;
    let raw = required_value(raw, invalid())?;
    let entry = decode(&raw, agent, seq)?;
    Ok((entry, hash_raw(raw.as_bytes()), raw.as_bytes().len()))
}

// formal: core — Accept only the row of this Agent at the expected position. | BSON and the shared row codec | Report a foreign creation lineage like any other damage. | agent_log_storage::inactivity::audit::rules::audited_row
pub fn decode(
    raw: &RawDocument,
    agent: &Agent,
    seq: u64,
) -> Result<AgentLogEntry, SandboxStoreError> {
    let document = Document::try_from(raw).map_err(|_| invalid())?;
    let entry = read_entry(&document)?;
    if !audited_row(entry.agent_id.as_str(), agent.id.as_str(), entry.seq, seq) {
        return Err(invalid());
    }
    check_creation_in(&entry, &agent.workspace_id, agent.creation_worktree_id())
        .map_err(|_| invalid())?;
    Ok(entry)
}
