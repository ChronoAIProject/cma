//! The steps of a retirement seal that the owners of Agents, debts, budgets and usage keep.

use std::collections::HashMap;

use cma_core_store::operation_claims::folded_retirement::FoldedClaim;
use cma_core_store::sandbox_storage::retirement_prefetch::PrefetchedCommandSettlement;
use cma_core_store::sandbox_transactions::retirement_admission::PendingRetirement;
use cma_core_store::sandbox_transactions::retirement_finish::{
    RetirementEnd, RetirementFinishCalls, SealedDebts, SealedRetirement, UsageCalls,
};
use layer2_core::sandbox_usage::{SandboxUsage, UsageEvent};
use mongodb::bson::RawDocumentBuf;

use super::*;
use crate::store::agent_commands::batch_settle::PlannedBudgetSettlements;
use crate::store::native_retirement_action::batch_close::{
    finish_owned_agents_budget_settlement, plan_legacy_agents_batch, plan_owned_agents_settlement,
    OwnedAgentSettlement,
};
use crate::store::native_retirement_action::bulk_batch::{WriteCheck, WriteErrorClass};
use crate::store::native_retirement_action::RetirementInventory;
use crate::store::sandbox_usage::{
    lifecycle_events_for_document_with_usage, plan_lifecycle_events_for_sandbox, UsageStateWrite,
};

/// The inventory with the rows that the admission read ahead for it.
struct CapturedEnd {
    inventory: RetirementInventory,
    origin: Origin,
    accepted_at_ms: i64,
    retiring_parent: Option<Document>,
    log_tails: Option<HashMap<String, Vec<RawDocumentBuf>>>,
    commands: Option<PrefetchedCommandSettlement>,
}

/// The closed Agents whose commands are not settled yet.
struct OpenSettlement {
    agents: Vec<OwnedAgentSettlement>,
    commands: Option<PrefetchedCommandSettlement>,
}

type FinishCalls = RetirementFinishCalls<
    MongoSandboxStore,
    CapturedEnd,
    OpenSettlement,
    PlannedBudgetSettlements,
    Vec<(SandboxUsage, UsageEvent)>,
>;

const CALLS: FinishCalls = RetirementFinishCalls {
    close_agents: |store, tx, end, batch| {
        Box::pin(async move {
            let mut closed = Vec::new();
            let mut settlement = OpenSettlement {
                agents: Vec::new(),
                commands: end.commands.take(),
            };
            if let Some(deferred) = end.inventory.deferred_agents.take() {
                closed = deferred.deleted_agent_ids;
                batch.extend(deferred.segmented_writes);
                settlement.agents = deferred.segmented_settlements;
                plan_legacy_agents_batch(
                    store,
                    tx,
                    &end.origin,
                    &deferred.lease,
                    deferred.legacy,
                    end.log_tails.as_ref(),
                    batch,
                    &mut settlement.agents,
                )
                .await?;
            }
            Ok((closed, settlement))
        })
    },
    seal_debts: |store, tx, end, batch| {
        Box::pin(async move {
            let parent = end.retiring_parent.as_ref();
            let (expected, no_effect) = end
                .inventory
                .plan_or_write_debts(store, tx, &end.origin, end.accepted_at_ms, parent, batch)
                .await?;
            validate_expected_debts(&end.origin, &expected)?;
            Ok(SealedDebts {
                expected,
                no_effect,
            })
        })
    },
    queue_settlement: |store, tx, open, at, batch| {
        let commands = open.commands.take();
        Box::pin(plan_owned_agents_settlement(
            store,
            tx,
            &open.agents,
            at,
            commands,
            batch,
        ))
    },
    finish_settlement: |store, tx, open, at, budgets| {
        Box::pin(finish_owned_agents_budget_settlement(
            store,
            tx,
            &open.agents,
            at,
            budgets,
        ))
    },
    usage: UsageCalls {
        queue: |store, tx, (sandbox, events), prefetched, batch| {
            Box::pin(async move {
                let planned =
                    plan_lifecycle_events_for_sandbox(store, tx, sandbox, events, None, prefetched)
                        .await?;
                let Some(planned) = planned else {
                    return Ok(None);
                };
                let states = store.sandbox_usage.namespace();
                match planned.state_write {
                    UsageStateWrite::Insert(state) => {
                        batch.push_insert(states, state, WriteErrorClass::Default);
                    }
                    UsageStateWrite::Replace { filter, document } => batch.push_replace_one(
                        states,
                        filter,
                        document,
                        false,
                        WriteCheck::MatchedOne,
                        WriteErrorClass::Default,
                    ),
                }
                let rows = store.sandbox_usage_events.namespace();
                for event in planned.event_docs {
                    batch.push_insert(rows.clone(), event, WriteErrorClass::Default);
                }
                Ok(Some(planned.emitted))
            })
        },
        export: |store, tx, sandbox, emitted| {
            Box::pin(async move {
                if let Some(capture) = &store.usage_capture {
                    for (state, event) in &emitted {
                        capture.record(tx, state, event, sandbox).await?;
                    }
                }
                Ok(())
            })
        },
        append: |store, tx, (row, events), prefetched| {
            Box::pin(async move {
                let sandbox = lifecycle_events_for_document_with_usage(
                    store, tx, row, events, None, prefetched,
                )
                .await?;
                Ok(sandbox)
            })
        },
    },
};

/// Seal the retirement after its inventory, in the transaction that admitted it.
pub(in crate::store) async fn finish_seal(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    prepared: PendingRetirement,
    mut inventory: RetirementInventory,
    folded_claim: Option<&FoldedClaim<'_>>,
) -> Result<SealedRetirement, ApplyError> {
    let end = RetirementEnd {
        deferred_parent: prepared.deferred_parent,
        previous_status: prepared.previous_status,
        now: prepared.now,
        preceding_pause: prepared.preceding_pause,
        preceding_replacement: prepared.preceding_replacement,
        closed_agents: std::mem::take(&mut inventory.pre_closed_agent_ids),
        removed_workspaces: std::mem::take(&mut inventory.removed_workspace_ids),
        workspace_writes: std::mem::take(&mut inventory.workspace_writes),
        usage: prepared.prefetch.sandbox_usage,
        inventory: CapturedEnd {
            inventory,
            origin: origin(&prepared.receipt, prepared.receipt.op_fence),
            accepted_at_ms: prepared.receipt.accepted_at_ms,
            retiring_parent: prepared.retiring_parent,
            log_tails: prepared.prefetch.legacy_log_tails,
            commands: prepared.prefetch.command_settlement,
        },
        receipt: prepared.receipt,
    };
    let core = store.core();
    core.finish_retirement_seal(store, tx, end, folded_claim, &CALLS)
        .await
}
