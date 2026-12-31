use super::super::batch_close::{DeferredAgentsBatch, DeferredLegacyAgent, OwnedAgentSettlement};
use super::super::bulk_batch::RetirementWriteBatch;
use super::MongoSandboxStore;
use crate::store::agent_log_segments::transaction_scope::RetiredAgentScope;
use crate::store::outbox_debts::Origin;
use crate::store::sandbox_transactions::atomic_retire::retire_prefetch::{
    SegmentedAgentPrefetch, PREFETCH_AGENT_LIMIT,
};
use crate::store::sandbox_transactions::ApplyError as RetirementApplyError;
use cma_core_store::sandbox_storage::retirement_child_close::{
    retired_child_fields, RetiredParent,
};
use layer2_core::ids::AgentId;
use layer2_core::sandbox::store::{retirement_debt_is_local, SandboxStoreError};
use mongodb::bson::{doc, Document};

pub(in crate::store::native_retirement_action) enum ClosedAgents {
    None,
    Deferred(DeferredAgentsBatch),
    Paged { deleted_agent_ids: Vec<AgentId> },
}

pub(in crate::store::native_retirement_action) async fn close_agents(
    store: &MongoSandboxStore,
    scope: &mut crate::store::agent_log_segments::transaction_scope::TransactionScope<'_>,
    origin: &Origin,
    at: &str,
    lease: &Document,
    mut prefetched: Option<Vec<Document>>,
    mut segmented_prefetch: Option<SegmentedAgentPrefetch>,
) -> Result<ClosedAgents, RetirementApplyError> {
    use crate::store::agent_log_integrity::TransactionLogError;
    use crate::store::agent_log_segments::{
        conversation::{plan_retirement, RetirementPublication},
        read_format,
    };
    use crate::store::agents::read_agent;

    let parent = RetiredParent {
        owner: origin.owner_id.as_str(),
        sandbox: origin.sandbox_id.as_str(),
    };
    if let Some(rows) = prefetched.take() {
        if rows.len() < PREFETCH_AGENT_LIMIT {
            if rows.is_empty() {
                return Ok(ClosedAgents::None);
            }
            let mut legacy = Vec::new();
            let mut segmented_writes = RetirementWriteBatch::with_capacity(rows.len() * 6);
            let mut segmented_settlements = Vec::new();
            let mut deleted_agent_ids = Vec::with_capacity(rows.len());
            for row in rows {
                let current = read_agent(&row).map_err(RetirementApplyError::Domain)?;
                retired_child_fields(&row, parent, "deleted")?;
                if !retirement_debt_is_local(&current) {
                    return Err(RetirementApplyError::Domain(SandboxStoreError::Conflict));
                }
                let (mut next, mut logs) =
                    crate::sandbox::native_retire::terminal_agent(&current, at)
                        .map_err(RetirementApplyError::Domain)?;
                crate::store::agent_conversation_store::checkpoint::finish_published_text(
                    &row, &current, &mut next, &mut logs,
                )
                .map_err(RetirementApplyError::Domain)?;
                deleted_agent_ids.push(current.id.clone());
                if let Some((incarnation, _)) =
                    read_format(&row).map_err(RetirementApplyError::Domain)?
                {
                    store.segment_logs.note_observed();
                    let prefetched_for_agent = segmented_prefetch
                        .as_mut()
                        .map(|cache| cache.take_for_agent(current.id.as_str(), incarnation));
                    let retirement = RetirementPublication {
                        current: &current,
                        next: &next,
                        logs: &logs,
                        lease: lease.clone(),
                    };
                    let (fence, event_cursor) = plan_retirement(
                        store,
                        scope,
                        retirement,
                        &row,
                        prefetched_for_agent,
                        true,
                        &mut segmented_writes,
                    )
                    .await
                    .map_err(|error| match error {
                        TransactionLogError::Driver(error) => RetirementApplyError::Driver(error),
                        TransactionLogError::Domain(error) => RetirementApplyError::Domain(error),
                    })?;
                    segmented_settlements.push(OwnedAgentSettlement {
                        previous_agent: current,
                        op_id: origin.op_id.clone(),
                        op_fence: fence,
                        event_cursor,
                    });
                } else {
                    legacy.push(DeferredLegacyAgent {
                        row,
                        current,
                        next,
                        logs,
                    });
                }
            }
            return Ok(ClosedAgents::Deferred(DeferredAgentsBatch {
                lease: lease.clone(),
                legacy,
                segmented_writes,
                segmented_settlements,
                deleted_agent_ids,
            }));
        }
        prefetched = Some(rows);
    }

    const PAGE_SIZE: u32 = PREFETCH_AGENT_LIMIT as u32;
    let filter = doc! {
        "sandbox_id": origin.sandbox_id.as_str(), "status": {"$ne": "deleted"},
    };
    let mut deleted_agent_ids = Vec::new();
    loop {
        let rows = match prefetched.take() {
            Some(rows) => rows,
            None => scope
                .find_page(&store.agents, filter.clone(), doc! {"_id": 1}, PAGE_SIZE)
                .await
                .map_err(RetirementApplyError::Driver)?,
        };
        let last_page = rows.len() < PAGE_SIZE as usize;
        let mut page_batch = RetirementWriteBatch::with_capacity(rows.len() * 6);
        let mut page_settlements = Vec::with_capacity(rows.len());
        let mut page_legacy = Vec::new();
        for row in rows {
            let current = read_agent(&row).map_err(RetirementApplyError::Domain)?;
            retired_child_fields(&row, parent, "deleted")?;
            if !retirement_debt_is_local(&current) {
                return Err(RetirementApplyError::Domain(SandboxStoreError::Conflict));
            }
            let (mut next, mut logs) = crate::sandbox::native_retire::terminal_agent(&current, at)
                .map_err(RetirementApplyError::Domain)?;
            crate::store::agent_conversation_store::checkpoint::finish_published_text(
                &row, &current, &mut next, &mut logs,
            )
            .map_err(RetirementApplyError::Domain)?;
            deleted_agent_ids.push(current.id.clone());
            if read_format(&row)
                .map_err(RetirementApplyError::Domain)?
                .is_some()
            {
                let retirement = RetirementPublication {
                    current: &current,
                    next: &next,
                    logs: &logs,
                    lease: lease.clone(),
                };
                let (fence, event_cursor) =
                    plan_retirement(store, scope, retirement, &row, None, true, &mut page_batch)
                        .await
                        .map_err(|error| match error {
                            TransactionLogError::Driver(error) => {
                                RetirementApplyError::Driver(error)
                            }
                            TransactionLogError::Domain(error) => {
                                RetirementApplyError::Domain(error)
                            }
                        })?;
                page_settlements.push(OwnedAgentSettlement {
                    previous_agent: current,
                    op_id: origin.op_id.clone(),
                    op_fence: fence,
                    event_cursor,
                });
            } else {
                page_legacy.push((row, current, next, logs));
            }
        }
        if !page_batch.is_empty() {
            scope.execute_retirement_batch(store, page_batch).await?;
        }
        for (row, current, next, logs) in page_legacy {
            let retirement = RetirementPublication {
                current: &current,
                next: &next,
                logs: &logs,
                lease: lease.clone(),
            };
            let (fence, event_cursor) = scope
                .publish_legacy_retirement(store, &row, retirement)
                .await?;
            scope
                .record_agent_retirement_settlement(store, &next, lease, fence)
                .await?;
            page_settlements.push(OwnedAgentSettlement {
                previous_agent: current,
                op_id: origin.op_id.clone(),
                op_fence: fence,
                event_cursor,
            });
        }
        if !page_settlements.is_empty() {
            scope
                .settle_retired_agents_batch(store, &page_settlements, at)
                .await?;
        }
        if last_page {
            return Ok(if deleted_agent_ids.is_empty() {
                ClosedAgents::None
            } else {
                ClosedAgents::Paged { deleted_agent_ids }
            });
        }
    }
}
