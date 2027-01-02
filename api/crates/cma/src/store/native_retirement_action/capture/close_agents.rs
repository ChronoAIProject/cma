use super::super::batch_close::{DeferredAgentsBatch, DeferredLegacyAgent, OwnedAgentSettlement};
use super::super::bulk_batch::RetirementWriteBatch;
use super::MongoSandboxStore;
use crate::store::agent_log_segments::transaction_scope::RetiredAgentScope;
use crate::store::outbox_debts::Origin;
use crate::store::sandbox_transactions::atomic_retire::retire_prefetch::{
    SegmentedAgentPrefetch, PREFETCH_AGENT_LIMIT,
};
use crate::store::sandbox_transactions::ApplyError as RetirementApplyError;
use cma_operation_runner::fenced_timeout::retire_children_rules::{
    retire_agent_step, retire_agents_format, retire_agents_input, retire_agents_page,
    AgentCloseResult, RetiredAgentFormat, RetiredAgentInput, RetiredAgentPage, RetiredAgentStep,
};
use layer2_core::ids::AgentId;
use layer2_core::sandbox::store::{retirement_debt_is_local, SandboxStoreError};
use mongodb::bson::{doc, Document};

pub(in crate::store::native_retirement_action) type ClosedAgents =
    AgentCloseResult<DeferredAgentsBatch, Vec<AgentId>>;

// formal: blocked — Close the actual prefetched or paged Agents in the parent transaction. | MongoDB page reads, log writes and settlements | The retire_children_rules select routing, format, write order and continuation. The original per-Agent log preparation remains a separate dependency. | store::native_retirement_action::capture::close_agents::tests::retirement_writes_both_agent_formats_and_settles_the_page
pub(in crate::store::native_retirement_action) async fn close_agents(
    store: &MongoSandboxStore,
    scope: &mut crate::store::agent_log_segments::transaction_scope::TransactionScope<'_>,
    origin: &Origin,
    at: &str,
    lease: &Document,
    prefetched: Option<Vec<Document>>,
    mut segmented_prefetch: Option<SegmentedAgentPrefetch>,
) -> Result<ClosedAgents, RetirementApplyError> {
    use crate::store::agent_log_integrity::TransactionLogError;
    use crate::store::agent_log_segments::{
        conversation::{plan_retirement, RetirementPublication},
        read_format, writer_commit,
    };
    use crate::store::agents::read_agent;

    let mut prefetched = match retire_agents_input(prefetched, PREFETCH_AGENT_LIMIT) {
        RetiredAgentInput::Empty => return Ok(ClosedAgents::None),
        RetiredAgentInput::Deferred(rows) => {
            let mut legacy = Vec::new();
            let mut segmented_writes = RetirementWriteBatch::with_capacity(rows.len() * 6);
            let mut segmented_settlements = Vec::new();
            let mut deleted_agent_ids = Vec::with_capacity(rows.len());
            for row in rows {
                let current = read_agent(&row).map_err(RetirementApplyError::Domain)?;
                crate::store::native_retirement_action::transaction::child_status_fields(
                    &row, origin, "deleted",
                )?;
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
                if let RetiredAgentFormat::Segmented((incarnation, _)) =
                    retire_agents_format(read_format(&row)).map_err(RetirementApplyError::Domain)?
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
                        store.logs(),
                        scope,
                        retirement,
                        &row,
                        prefetched_for_agent,
                        true,
                        writer_commit::queued(&mut segmented_writes),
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
        RetiredAgentInput::Page(rows) => Some(rows),
        RetiredAgentInput::Read => None,
    };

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
        let page_size = rows.len();
        let mut page_batch = RetirementWriteBatch::with_capacity(rows.len() * 6);
        let mut page_settlements = Vec::with_capacity(rows.len());
        let mut page_legacy = Vec::new();
        for row in rows {
            let current = read_agent(&row).map_err(RetirementApplyError::Domain)?;
            crate::store::native_retirement_action::transaction::child_status_fields(
                &row, origin, "deleted",
            )?;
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
            if let RetiredAgentFormat::Segmented(_) =
                retire_agents_format(read_format(&row)).map_err(RetirementApplyError::Domain)?
            {
                let retirement = RetirementPublication {
                    current: &current,
                    next: &next,
                    logs: &logs,
                    lease: lease.clone(),
                };
                let (fence, event_cursor) = plan_retirement(
                    store.logs(),
                    scope,
                    retirement,
                    &row,
                    None,
                    true,
                    writer_commit::queued(&mut page_batch),
                )
                .await
                .map_err(|error| match error {
                    TransactionLogError::Driver(error) => RetirementApplyError::Driver(error),
                    TransactionLogError::Domain(error) => RetirementApplyError::Domain(error),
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
        let has_segmented_writes = !page_batch.is_empty();
        let mut segmented = Some((page_batch, has_segmented_writes));
        let mut legacy = page_legacy.into_iter();
        let mut legacy_row = legacy.next();
        loop {
            match retire_agent_step(segmented.take(), legacy_row.take(), page_settlements.len()) {
                RetiredAgentStep::ExecuteSegmented(batch, pending_legacy) => {
                    scope.execute_retirement_batch(store, batch).await?;
                    legacy_row = pending_legacy;
                }
                RetiredAgentStep::WriteLegacy((row, current, next, logs)) => {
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
                    legacy_row = legacy.next();
                }
                RetiredAgentStep::Settle => {
                    scope
                        .settle_retired_agents_batch(store, &page_settlements, at)
                        .await?;
                    page_settlements.clear();
                }
                RetiredAgentStep::FinishPage => break,
            }
        }
        match retire_agents_page(page_size, PAGE_SIZE as usize, deleted_agent_ids.len()) {
            RetiredAgentPage::ReadAgain => {}
            RetiredAgentPage::FinishedEmpty => return Ok(ClosedAgents::None),
            RetiredAgentPage::FinishedWithAgents => {
                return Ok(ClosedAgents::Paged(deleted_agent_ids))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::agent_log_segments::{
        mongo_tests::fixtures, read_format, transaction_scope::TransactionScope,
    };
    use crate::store::outbox_debts::DebtResource;
    use crate::store::sandbox_maintenance::mongo_integration_tests::{
        active_sandbox, insert_agent, ready_agent,
    };
    use cma_core_store::agent_log_codec::read_entry;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::{AgentLogEntry, AgentLogKind};

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn retirement_writes_both_agent_formats_and_settles_the_page() {
        let (client, name) = fixtures::database("retirepage").await;
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let sandbox = active_sandbox("sbx_retire_page");
        let original = "2026-09-05T00:00:00Z";
        let at = "2026-09-05T00:00:01Z";
        let legacy = ready_agent(&sandbox, "agt_a_legacy_retire");
        insert_agent(&store, &legacy, original).await;
        let segmented = ready_agent(&sandbox, "agt_b_segmented_retire");
        let opened = AgentLogEntry {
            agent_id: segmented.id.clone(),
            seq: 1,
            appended_at: original.into(),
            kind: AgentLogKind::ConversationOpened {
                conversation_id: segmented.conversation.conversation_id.clone().unwrap(),
                runtime_generation: 1,
            },
        };
        let (segmented, entries) = fixtures::install(&store, segmented, vec![opened], 0, 1).await;
        fixtures::certify(&store, &segmented, &entries).await;

        let lease = ActiveOpLease::successor(
            None,
            "retire-page".into(),
            MajorOpKind::RetireSandbox,
            "fixture-member".into(),
            mongodb::bson::DateTime::parse_rfc3339_str(at)
                .unwrap()
                .timestamp_millis(),
        )
        .unwrap();
        let origin = Origin {
            resource: DebtResource::Sandbox(sandbox.id.clone()),
            sandbox_id: sandbox.id,
            owner_id: sandbox.owner,
            op_id: lease.op_id.clone(),
            op_fence: lease.op_fence,
            write_fence: lease.op_fence,
        };
        let lease_row = mongodb::bson::serialize_to_document(&lease).unwrap();
        let mut session = client.start_session().await.unwrap();
        let mut scope = TransactionScope::start(&mut session).await.unwrap();
        let outcome = close_agents(&store, &mut scope, &origin, at, &lease_row, None, None)
            .await
            .unwrap();
        assert!(matches!(
            outcome,
            ClosedAgents::Paged(ids) if ids == [legacy.id.clone(), segmented.id.clone()]
        ));
        scope.release().commit_transaction().await.unwrap();

        for (before, is_segmented) in [(legacy, false), (segmented, true)] {
            let row = store
                .agents
                .find_one(doc! {"_id": before.id.as_str()})
                .await
                .unwrap()
                .unwrap();
            assert_eq!(row.get_str("status").unwrap(), "deleted");
            assert_eq!(
                read_format(&row).unwrap().is_some(),
                is_segmented,
                "the existing format must select its own writer"
            );
            let settlement = row.get_document("agent_settled_operation").unwrap();
            assert_eq!(settlement.get_str("operation_id").unwrap(), &lease.op_id);
            assert_eq!(settlement.get_i64("op_fence").unwrap(), 1);
            assert_eq!(settlement.get_i64("observation_generation").unwrap(), 2);
            let row = store
                .agent_log
                .find_one(doc! {"agent_id": before.id.as_str(), "seq": 3_i64})
                .await
                .unwrap()
                .unwrap();
            let terminal = read_entry(&row).unwrap();
            assert_eq!(terminal.agent_id, before.id);
            assert_eq!(terminal.appended_at, at);
            assert!(matches!(terminal.kind, AgentLogKind::Deleted));
        }
        client.database(&name).drop().await.unwrap();
    }
}
