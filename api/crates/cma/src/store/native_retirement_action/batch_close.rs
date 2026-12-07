//! Set-based bulk child closure for sandbox retirement transactions.

use std::collections::HashMap;

use layer2_core::ids::AgentId;
use layer2_core::sandbox::store::{SandboxStoreError, MAX_AGENT_LOG_BATCH_SIZE};
use layer2_core::sandbox::{Agent, AgentLogEntry, AgentStatus};
use mongodb::bson::{doc, Bson, Document, RawDocumentBuf};
use mongodb::ClientSession;
use sha2::{Digest, Sha256};

use super::child_write::settle_retired_agent as record_agent_retirement_settlement;
use super::terminal_log::prepare_legacy_terminal_log;
use super::transaction::{child_error, known_fence, preempt_resource};
use crate::store::agent_commands::batch_settle::{settle_retired_agents, RetiredAgentSettlement};
use crate::store::agent_commands::ApplyError as CommandError;
use crate::store::agent_log_codec::{log_id, read_entry, turn_log_document};
use crate::store::agent_log_integrity::{
    fleet::telemetry, parse_integrity, PreparedAppend, INTEGRITY_FIELD, NORMAL_AGENT_LOG_ENTRIES,
    PHYSICAL_AGENT_LOG_BYTES, QUARANTINE_FIELD,
};
use crate::store::outbox_debts::Origin;
use crate::store::sandbox_mongo::{signed, MongoSandboxStore};
use crate::store::sandbox_transactions::ApplyError;

const UPDATE_BATCH_SIZE: usize = 64;
const INSERT_BATCH_SIZE: usize = 256;
const HASH_BYTES: usize = 32;
const PHYSICAL_AGENT_LOG_ENTRIES: u64 = NORMAL_AGENT_LOG_ENTRIES + 64 + 64;
const MAX_AGENT_LOG_DOCUMENT_BYTES: usize = 16 * 1024 * 1024;
const TERMINAL_STATUSES: [&str; 3] = ["retired", "deleted", "removed"];

pub(in crate::store) struct DeferredLegacyAgent {
    pub row: Document,
    pub current: Agent,
    pub next: Agent,
    pub logs: Vec<AgentLogEntry>,
}

pub(in crate::store) struct DeferredLegacyAgents {
    pub lease: Document,
    pub agents: Vec<DeferredLegacyAgent>,
}

pub(super) fn build_preempt_update(
    id: &str,
    current_fence: Option<u64>,
    lease: &Document,
    mut set_fields: Document,
) -> Result<(u64, Document), ApplyError> {
    let current = current_fence
        .map(|fence| signed(fence, "op_fence"))
        .transpose()
        .map_err(child_error)?;
    let next = current
        .unwrap_or_default()
        .checked_add(1)
        .ok_or_else(|| child_error("op_fence exceeds the BSON integer range"))?;
    let next_fence = u64::try_from(next).map_err(child_error)?;
    let mut op_lease = lease.clone();
    op_lease.insert("op_fence", next);
    set_fields.insert("op_lease", op_lease);
    let filter = doc! {
        "_id": id,
        "op_lease.op_fence": current,
        "status": { "$nin": TERMINAL_STATUSES },
    };
    Ok((
        next_fence,
        doc! {
            "q": filter,
            "u": { "$set": set_fields },
            "upsert": false,
            "multi": false,
        },
    ))
}

/// Execute ordered single-collection updates in bounded batches inside the
/// active transaction using the collection-scoped `update` command.
pub(super) async fn run_ordered_updates(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    collection_name: &str,
    updates: Vec<Document>,
    comment: &str,
) -> Result<(), ApplyError> {
    if updates.is_empty() {
        return Ok(());
    }
    let database = store.client.database(&store.sandboxes.namespace().db);
    let mut iter = updates.into_iter();
    loop {
        let chunk: Vec<Document> = iter.by_ref().take(UPDATE_BATCH_SIZE).collect();
        if chunk.is_empty() {
            break;
        }
        let expected = chunk.len() as i64;
        let reply = database
            .run_command(doc! {
                "update": collection_name,
                "updates": chunk,
                "ordered": true,
                "comment": comment,
            })
            .session(&mut *tx)
            .await
            .map_err(ApplyError::Driver)?;
        let matched = match reply.get("n") {
            Some(Bson::Int32(n)) => i64::from(*n),
            Some(Bson::Int64(n)) => *n,
            _ => -1,
        };
        let no_errors = match reply.get("writeErrors") {
            None => true,
            Some(Bson::Array(errors)) => errors.is_empty(),
            _ => false,
        };
        if matched != expected || !no_errors || reply.contains_key("writeConcernError") {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
    }
    Ok(())
}

/// Close a validated cohort of legacy Agents in set-based batches within the
/// caller's retirement transaction, returning deleted Agent IDs in `_id` order.
#[allow(clippy::too_many_arguments)]
pub(in crate::store) async fn close_legacy_agents_batch(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    origin: &Origin,
    at: &str,
    lease: &Document,
    agents: Vec<DeferredLegacyAgent>,
    prefetched_unfinished_commands: Option<Vec<Document>>,
) -> Result<Vec<AgentId>, ApplyError> {
    if agents.is_empty() {
        return Ok(Vec::new());
    }
    let op_id = lease.get_str("op_id").map_err(child_error)?;
    if op_id.is_empty() || op_id != origin.op_id {
        return Err(child_error("retirement child lease op_id disagrees"));
    }

    let mut parsed_integrities = Vec::with_capacity(agents.len());
    let mut fast_ok = vec![false; agents.len()];
    let mut log_clauses = Vec::with_capacity(agents.len());
    let mut expected_tails = 0_usize;
    for (idx, item) in agents.iter().enumerate() {
        let parsed = if store.bounded_log_enabled(&item.current.id)
            && !item.row.contains_key(QUARANTINE_FIELD)
        {
            match parse_integrity(&item.row) {
                Ok(Some(integrity))
                    if integrity.head_seq == item.current.conversation.last_seq
                        && integrity.bound_agent_revision == item.current.revision
                        && integrity.history_identity == history_identity(&item.current)
                        && integrity.entry_count == integrity.head_seq
                        && integrity.entry_count <= PHYSICAL_AGENT_LOG_ENTRIES
                        && integrity.encoded_bytes <= PHYSICAL_AGENT_LOG_BYTES
                        && (integrity.head_seq > 0
                            || (integrity.encoded_bytes == 0
                                && integrity.head_hash == [0_u8; HASH_BYTES]))
                        && integrity.semantic.through_seq == integrity.head_seq
                        && integrity.semantic.valid
                        && integrity.semantic.matches_agent(&item.current) =>
                {
                    fast_ok[idx] = true;
                    if integrity.head_seq > 0 {
                        expected_tails += 1;
                        log_clauses.push(doc! {
                            "agent_id": item.current.id.as_str(),
                            "seq": { "$gte": integrity.head_seq as i64 },
                        });
                    } else {
                        log_clauses.push(doc! { "agent_id": item.current.id.as_str() });
                    }
                    Some(integrity)
                }
                _ => None,
            }
        } else {
            None
        };
        parsed_integrities.push(parsed);
    }

    if !log_clauses.is_empty() {
        let filter = if log_clauses.len() == 1 {
            log_clauses.pop().expect("single agent log clause")
        } else {
            doc! { "$or": log_clauses }
        };
        let mut tails: HashMap<String, (String, AgentLogEntry, [u8; HASH_BYTES])> =
            HashMap::with_capacity(expected_tails);
        let mut counts: HashMap<String, usize> = HashMap::with_capacity(expected_tails);
        let mut cursor = store
            .agent_log
            .clone_with_type::<RawDocumentBuf>()
            .find(filter)
            .limit(expected_tails as i64 + 1)
            .session(&mut *tx)
            .await
            .map_err(ApplyError::Driver)?;
        let (mut observed, mut invalid_scan) = (0_usize, false);
        while cursor.advance(&mut *tx).await.map_err(ApplyError::Driver)? {
            observed += 1;
            let raw = cursor.current();
            let hash = hash_raw(raw.as_bytes());
            let parsed = (observed <= expected_tails)
                .then(|| Document::try_from(raw).ok())
                .flatten()
                .and_then(|doc| {
                    Some((
                        doc.get_str("_id").ok()?.to_owned(),
                        doc.get_str("agent_id").ok()?.to_owned(),
                        read_entry(&doc).ok()?,
                    ))
                });
            let Some((id, row_agent, entry)) = parsed else {
                invalid_scan = true;
                break;
            };
            *counts.entry(row_agent.clone()).or_insert(0) += 1;
            tails.insert(id, (row_agent, entry, hash));
        }
        if invalid_scan {
            fast_ok.fill(false);
        } else {
            for (idx, item) in agents.iter().enumerate() {
                let Some(integrity) = parsed_integrities[idx].as_ref().filter(|_| fast_ok[idx])
                else {
                    fast_ok[idx] = false;
                    continue;
                };
                let count = counts.get(item.current.id.as_str()).copied().unwrap_or(0);
                fast_ok[idx] = if integrity.head_seq == 0 {
                    count == 0
                } else {
                    count == 1
                        && tails
                            .get(&log_id(&item.current.id, integrity.head_seq))
                            .is_some_and(|(row_agent, entry, hash)| {
                                row_agent == item.current.id.as_str()
                                    && entry.agent_id == item.current.id
                                    && entry.seq == integrity.head_seq
                                    && *hash == integrity.head_hash
                            })
                };
            }
        }
    }

    let mut agent_updates = Vec::with_capacity(agents.len());
    let mut fallback_agents = Vec::new();
    let mut all_raw_logs = Vec::with_capacity(agents.len());
    let mut fences = vec![0_u64; agents.len()];

    for (idx, (item, parsed)) in agents.iter().zip(parsed_integrities).enumerate() {
        let prepared = if fast_ok[idx] {
            telemetry::record(telemetry::Event::WriteScanAvoided);
            let mut integrity = parsed.expect("verified fast-path integrity");
            let semantic = integrity
                .semantic
                .after_append(&item.logs, &item.next)
                .map_err(ApplyError::Domain)?;
            let prepared = prepare_fast_delete_append(
                &item.current,
                integrity.entry_count,
                integrity.encoded_bytes,
                integrity.head_hash,
                &item.logs,
                semantic.through_seq,
            )
            .map_err(ApplyError::Domain)?;
            integrity.head_seq = prepared.head_seq;
            integrity.entry_count = prepared.head_seq;
            integrity.encoded_bytes = prepared.encoded_bytes;
            integrity.head_hash = prepared.head_hash;
            integrity.bound_agent_revision = item.next.revision;
            integrity.semantic = semantic;
            PreparedAppend {
                integrity: integrity.to_document().map_err(ApplyError::Domain)?,
                documents: prepared.documents,
            }
        } else {
            prepare_legacy_terminal_log(store, tx, &item.row, &item.current, &item.next, &item.logs)
                .await?
        };
        if item.next.id != item.current.id
            || item.next.owner != item.current.owner
            || item.next.sandbox_id != item.current.sandbox_id
            || item.next.created_at != item.current.created_at
            || item.next.status != AgentStatus::Deleted
            || item.next.conversation.active_turn.is_some()
        {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        let mut fields = crate::store::agents::agent_replacement_fields(&item.next)
            .map_err(ApplyError::Domain)?;
        fields.insert(
            "last_seq",
            i64::try_from(item.next.conversation.last_seq).map_err(child_error)?,
        );
        fields.insert(INTEGRITY_FIELD, prepared.integrity);
        all_raw_logs.extend(prepared.documents);

        if let Some(current_fence) = known_fence(&item.row) {
            let revision =
                signed(item.next.revision, "Agent retirement revision").map_err(child_error)?;
            let next_fence_i64 = current_fence
                .map(|fence| signed(fence, "op_fence"))
                .transpose()
                .map_err(child_error)?
                .unwrap_or_default()
                .checked_add(1)
                .ok_or_else(|| child_error("op_fence exceeds the BSON integer range"))?;
            fields.insert(
                "agent_settled_operation",
                doc! {
                    "operation_id": op_id,
                    "op_fence": next_fence_i64,
                    "observation_generation": revision,
                },
            );
            let (fence, update) =
                build_preempt_update(item.current.id.as_str(), current_fence, lease, fields)?;
            fences[idx] = fence;
            agent_updates.push(update);
        } else {
            fallback_agents.push((idx, fields));
        }
    }

    run_ordered_updates(
        store,
        tx,
        store.agents.name(),
        agent_updates,
        "lifecycle.preempt",
    )
    .await?;
    for (idx, fields) in fallback_agents {
        let item = &agents[idx];
        let fence = preempt_resource(
            &store.agents,
            tx,
            item.current.id.as_str(),
            lease,
            doc! { "$set": fields },
        )
        .await?;
        record_agent_retirement_settlement(store, tx, &item.next, lease, fence).await?;
        fences[idx] = fence;
    }

    if !all_raw_logs.is_empty() {
        let log_collection = store.agent_log.clone_with_type::<RawDocumentBuf>();
        let mut iter = all_raw_logs.into_iter();
        loop {
            let chunk: Vec<RawDocumentBuf> = iter.by_ref().take(INSERT_BATCH_SIZE).collect();
            if chunk.is_empty() {
                break;
            }
            log_collection
                .insert_many(chunk)
                .ordered(true)
                .session(&mut *tx)
                .await
                .map_err(ApplyError::Driver)?;
        }
    }

    let settlements: Vec<RetiredAgentSettlement<'_>> = agents
        .iter()
        .zip(&fences)
        .map(|(item, &op_fence)| RetiredAgentSettlement {
            previous_agent: &item.current,
            op_id: &origin.op_id,
            op_fence,
            event_cursor: item.next.conversation.last_seq,
        })
        .collect();
    settle_retired_agents(store, tx, &settlements, at, prefetched_unfinished_commands)
        .await
        .map_err(|error| match error {
            CommandError::Driver(error) => ApplyError::Driver(error),
            CommandError::Domain(error) => {
                ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
            }
        })?;

    Ok(agents.into_iter().map(|item| item.current.id).collect())
}

struct FastDeleteAppend {
    head_seq: u64,
    encoded_bytes: usize,
    head_hash: [u8; HASH_BYTES],
    documents: Vec<RawDocumentBuf>,
}

fn prepare_fast_delete_append(
    agent: &Agent,
    entry_count: u64,
    encoded_bytes: usize,
    head_hash: [u8; HASH_BYTES],
    appended: &[AgentLogEntry],
    semantic_through_seq: u64,
) -> Result<FastDeleteAppend, SandboxStoreError> {
    if appended.len() > MAX_AGENT_LOG_BATCH_SIZE {
        return Err(SandboxStoreError::AgentLogCapacityExceeded);
    }
    let mut documents = Vec::with_capacity(appended.len());
    let mut active_turn = agent.conversation.active_turn;
    let mut pending_bytes = 0_usize;
    for (offset, entry) in appended.iter().enumerate() {
        let expected = entry_count
            .checked_add(offset as u64)
            .and_then(|value| value.checked_add(1))
            .ok_or(SandboxStoreError::SequenceConflict)?;
        if entry.agent_id != agent.id || entry.seq != expected {
            return Err(SandboxStoreError::SequenceConflict);
        }
        let raw = RawDocumentBuf::try_from(&turn_log_document(entry, &mut active_turn)?)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let doc_bytes = raw.as_bytes().len();
        if doc_bytes > MAX_AGENT_LOG_DOCUMENT_BYTES {
            return Err(SandboxStoreError::AgentLogCapacityExceeded);
        }
        pending_bytes = pending_bytes
            .checked_add(doc_bytes)
            .ok_or(SandboxStoreError::AgentLogCapacityExceeded)?;
        documents.push(raw);
    }
    let pending_count =
        u64::try_from(documents.len()).map_err(|_| SandboxStoreError::AgentLogCapacityExceeded)?;
    let head_seq = entry_count
        .checked_add(pending_count)
        .ok_or(SandboxStoreError::SequenceConflict)?;
    if head_seq > PHYSICAL_AGENT_LOG_ENTRIES {
        return Err(SandboxStoreError::AgentLogCapacityExceeded);
    }
    let total_bytes = encoded_bytes
        .checked_add(pending_bytes)
        .filter(|total| *total <= PHYSICAL_AGENT_LOG_BYTES)
        .ok_or(SandboxStoreError::AgentLogCapacityExceeded)?;
    if semantic_through_seq != head_seq {
        return Err(SandboxStoreError::Corrupt(
            "append checkpoint does not cover the final log head".into(),
        ));
    }
    let next_hash = documents
        .last()
        .map_or(head_hash, |raw| hash_raw(raw.as_bytes()));
    Ok(FastDeleteAppend {
        head_seq,
        encoded_bytes: total_bytes,
        head_hash: next_hash,
        documents,
    })
}

fn hash_raw(raw: &[u8]) -> [u8; HASH_BYTES] {
    let mut digest = Sha256::new();
    digest.update(b"cma.agent-log.head.v1\0");
    digest.update(raw);
    digest.finalize().into()
}

fn update_hash_material(digest: &mut Sha256, value: &str) {
    digest.update((value.len() as u64).to_le_bytes());
    digest.update(value.as_bytes());
}

fn history_identity(agent: &Agent) -> [u8; HASH_BYTES] {
    let mut digest = Sha256::new();
    digest.update(b"cma.agent-log.history.v1\0");
    for value in [
        agent.id.as_str(),
        agent.creation_key.as_str(),
        agent.creation_fingerprint.as_str(),
        agent.created_at.as_str(),
        agent.workspace_id.as_str(),
        agent.creation_worktree_id().as_str(),
    ] {
        update_hash_material(&mut digest, value);
    }
    digest.finalize().into()
}
