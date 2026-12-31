//! Set-based bulk child closure for sandbox retirement transactions.

use std::collections::HashMap;

use layer2_core::ids::AgentId;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, AgentLogEntry, AgentStatus};
use mongodb::bson::{doc, Document, RawDocumentBuf};
use mongodb::ClientSession;

use cma_core_store::agent_log_segments::writer_plan::PHYSICAL_AGENT_LOG_ENTRIES;
use cma_core_store::agent_log_storage::metadata::{hash_raw, history_identity};
use cma_core_store::sandbox_storage::retirement_log_tail::{
    prepare_fast_delete_append, verify_prefetched_tail, HASH_BYTES,
};
use cma_core_store::sandbox_storage::retirement_terminal_log::{
    preempt_retired_row, prepare_legacy_terminal_log, terminal_agent_fields, LegacyAgentEnd,
};

use super::bulk_batch::{
    raw_doc_to_exact_document, RetirementWriteBatch, WriteCheck, WriteErrorClass,
};
use super::transaction::{child_error, known_fence};
use crate::store::agent_commands::batch_settle::{
    finish_budget_settlements, plan_retired_agents_batch, PlannedBudgetSettlements,
    RetiredAgentSettlement,
};
use crate::store::agent_commands::ApplyError as CommandError;
use crate::store::agent_log_integrity::{
    complete_audit, fleet::telemetry, parse_integrity, PreparedAppend, PHYSICAL_AGENT_LOG_BYTES,
    QUARANTINE_FIELD,
};
use crate::store::agent_log_segments::source_keys::CmaReadPort;
use crate::store::agent_log_telemetry::ScanCaller;
use crate::store::outbox_debts::Origin;
use crate::store::sandbox_mongo::{signed, MongoSandboxStore};
use crate::store::sandbox_transactions::atomic_retire::retire_prefetch::PrefetchedCommandSettlement;
use crate::store::sandbox_transactions::ApplyError;
use cma_core_store::agent_log_codec::{log_id, read_entry};

const TERMINAL_STATUSES: [&str; 3] = ["retired", "deleted", "removed"];

pub(in crate::store) struct DeferredLegacyAgent {
    pub row: Document,
    pub current: Agent,
    pub next: Agent,
    pub logs: Vec<AgentLogEntry>,
}

pub(in crate::store) struct OwnedAgentSettlement {
    pub previous_agent: Agent,
    pub op_id: String,
    pub op_fence: u64,
    pub event_cursor: u64,
}

pub(in crate::store) struct DeferredAgentsBatch {
    pub lease: Document,
    pub legacy: Vec<DeferredLegacyAgent>,
    pub segmented_writes: RetirementWriteBatch,
    pub segmented_settlements: Vec<OwnedAgentSettlement>,
    pub deleted_agent_ids: Vec<AgentId>,
}

pub(super) fn build_preempt_filter_and_set(
    id: &str,
    current_fence: Option<u64>,
    lease: &Document,
    mut set_fields: Document,
) -> Result<(u64, Document, Document), ApplyError> {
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
    Ok((next_fence, filter, doc! { "$set": set_fields }))
}

/// Plan a validated cohort of legacy Agents into the caller's ordered
/// multi-collection `RetirementWriteBatch`, verifying raw `agent_log` tails
/// in memory when prefetched (0 Mongo RTTs) or via one bounded query fallback.
#[allow(clippy::too_many_arguments)]
pub(in crate::store) async fn plan_legacy_agents_batch(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    origin: &Origin,
    lease: &Document,
    agents: Vec<DeferredLegacyAgent>,
    prefetched_log_tails: Option<&HashMap<String, Vec<RawDocumentBuf>>>,
    batch: &mut RetirementWriteBatch,
    settlements: &mut Vec<OwnedAgentSettlement>,
) -> Result<(), ApplyError> {
    if agents.is_empty() {
        return Ok(());
    }
    let op_id = lease.get_str("op_id").map_err(child_error)?;
    if op_id.is_empty() || op_id != origin.op_id {
        return Err(child_error("retirement child lease op_id disagrees"));
    }

    let mut parsed_integrities = Vec::with_capacity(agents.len());
    let mut fast_ok = vec![false; agents.len()];
    let mut log_clauses = Vec::new();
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
                    if let Some(prefetched) = prefetched_log_tails {
                        fast_ok[idx] =
                            prefetched
                                .get(item.current.id.as_str())
                                .is_some_and(|rows| {
                                    verify_prefetched_tail(
                                        &item.current.id,
                                        integrity.head_seq,
                                        &integrity.head_hash,
                                        rows,
                                    )
                                });
                    } else {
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

    if prefetched_log_tails.is_none() && !log_clauses.is_empty() {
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

    let audit = complete_audit(store, ScanCaller::CommandReconciliation);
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
            let end = LegacyAgentEnd {
                current: &item.current,
                next: &item.next,
                logs: &item.logs,
            };
            prepare_legacy_terminal_log::<CmaReadPort>(&audit, tx, &item.row, end).await?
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
        let mut fields = terminal_agent_fields(&item.next, prepared.integrity)?;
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
            let (fence, filter, update) = build_preempt_filter_and_set(
                item.current.id.as_str(),
                current_fence,
                lease,
                fields,
            )?;
            fences[idx] = fence;
            batch.push_update_one(
                store.agents.namespace(),
                filter,
                update,
                false,
                WriteCheck::MatchedOne,
                WriteErrorClass::Default,
            );
        } else {
            fallback_agents.push((idx, fields));
        }
    }

    for (idx, fields) in fallback_agents {
        let item = &agents[idx];
        let fence = preempt_retired_row(
            &store.agents,
            tx,
            item.current.id.as_str(),
            lease,
            doc! { "$set": fields },
        )
        .await?;
        store
            .core()
            .settle_retired_agent(tx, &item.next, lease, fence)
            .await?;
        fences[idx] = fence;
    }

    for raw in &all_raw_logs {
        batch.push_insert(
            store.agent_log.namespace(),
            raw_doc_to_exact_document(raw)?,
            WriteErrorClass::Default,
        );
    }

    for (item, op_fence) in agents.into_iter().zip(fences) {
        settlements.push(OwnedAgentSettlement {
            previous_agent: item.current,
            op_id: origin.op_id.clone(),
            op_fence,
            event_cursor: item.next.conversation.last_seq,
        });
    }
    Ok(())
}

pub(in crate::store) async fn plan_owned_agents_settlement(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    settlements: &[OwnedAgentSettlement],
    at: &str,
    prefetched: Option<PrefetchedCommandSettlement>,
    batch: &mut RetirementWriteBatch,
) -> Result<PlannedBudgetSettlements, ApplyError> {
    if settlements.is_empty() {
        return Ok(PlannedBudgetSettlements::default());
    }
    let borrowed = borrow_settlements(settlements);
    plan_retired_agents_batch(store, tx, &borrowed, at, prefetched, batch)
        .await
        .map_err(command_error)
}

pub(in crate::store) async fn finish_owned_agents_budget_settlement(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    settlements: &[OwnedAgentSettlement],
    at: &str,
    planned: PlannedBudgetSettlements,
) -> Result<(), ApplyError> {
    if settlements.is_empty() {
        return Ok(());
    }
    let borrowed = borrow_settlements(settlements);
    finish_budget_settlements(store, tx, &borrowed, at, planned)
        .await
        .map_err(command_error)
}

pub(in crate::store) async fn settle_owned_agents(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    settlements: &[OwnedAgentSettlement],
    at: &str,
    prefetched: Option<PrefetchedCommandSettlement>,
) -> Result<(), ApplyError> {
    if settlements.is_empty() {
        return Ok(());
    }
    let mut batch = RetirementWriteBatch::default();
    let planned =
        plan_owned_agents_settlement(store, tx, settlements, at, prefetched, &mut batch).await?;
    batch.execute(&store.client, tx).await?;
    finish_owned_agents_budget_settlement(store, tx, settlements, at, planned).await
}

fn borrow_settlements(settlements: &[OwnedAgentSettlement]) -> Vec<RetiredAgentSettlement<'_>> {
    settlements
        .iter()
        .map(|item| RetiredAgentSettlement {
            previous_agent: &item.previous_agent,
            op_id: &item.op_id,
            op_fence: item.op_fence,
            event_cursor: item.event_cursor,
        })
        .collect()
}

fn command_error(error: CommandError) -> ApplyError {
    match error {
        CommandError::Driver(error) => ApplyError::Driver(error),
        CommandError::Domain(error) => {
            ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
        }
    }
}
