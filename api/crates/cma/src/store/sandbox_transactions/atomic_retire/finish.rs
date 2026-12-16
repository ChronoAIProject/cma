//! Post-inventory retirement seal finalization (merged bulk_write and unmerged fallback).

use super::admission::PendingSeal;
use super::claim_fold::FoldedClaim;
use super::merged_finish::{
    finish_merged_seal, finish_unmerged_seal, MergedFinishInput, UnmergedFinishInput,
};
use super::*;
use crate::sandbox::native_retire::RetirementOutcome;
use crate::store::native_retirement_action::batch_close::plan_legacy_agents_batch;
use crate::store::native_retirement_action::bulk_batch::RetirementWriteBatch;
use crate::store::native_retirement_action::RetirementInventory;
use layer2_core::sandbox::SandboxEventKind;

pub(in crate::store) async fn finish_seal(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    prepared: PendingSeal,
    inventory: RetirementInventory,
) -> Result<(RetirementOutcome, Sandbox), ApplyError> {
    let (outcome, sandbox, _) =
        finish_seal_with_claim(store, tx, prepared, inventory, None).await?;
    Ok((outcome, sandbox))
}

pub(in crate::store) async fn finish_seal_with_claim(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    prepared: PendingSeal,
    mut inventory: RetirementInventory,
    folded_claim: Option<&FoldedClaim<'_>>,
) -> Result<(RetirementOutcome, Sandbox, Option<Vec<u8>>), ApplyError> {
    let PendingSeal {
        previous: _,
        retiring_parent,
        deferred_parent,
        previous_status,
        previous_revision,
        preceding_pause,
        preceding_replacement,
        receipt,
        origin,
        now,
        prefetch,
    } = prepared;
    let deferred_agents = inventory.deferred_agents.take();
    let pre_closed_agent_ids = std::mem::take(&mut inventory.pre_closed_agent_ids);
    let workspace_writes = std::mem::take(&mut inventory.workspace_writes);
    let removed_workspace_ids = std::mem::take(&mut inventory.removed_workspace_ids);

    let mut agent_writes = RetirementWriteBatch::default();
    let mut settlements = Vec::new();
    let mut deleted_agent_ids = pre_closed_agent_ids;
    if let Some(deferred) = deferred_agents {
        deleted_agent_ids.extend(deferred.deleted_agent_ids);
        agent_writes.extend(deferred.segmented_writes);
        settlements.extend(deferred.segmented_settlements);
        plan_legacy_agents_batch(
            store,
            tx,
            &origin,
            &deferred.lease,
            deferred.legacy,
            prefetch.legacy_log_tails.as_ref(),
            &mut agent_writes,
            &mut settlements,
        )
        .await?;
    }

    let mut debt_writes = RetirementWriteBatch::default();
    let (debts, no_effect) = inventory
        .plan_or_write_debts(
            store,
            tx,
            &origin,
            receipt.accepted_at_ms,
            retiring_parent.as_ref(),
            &mut debt_writes,
        )
        .await?;
    validate_expected_debts(&origin, &debts)?;
    let mut seal = doc! { "receipt": encode(&receipt)? };
    if let Some(pause) = preceding_pause {
        seal.insert("preceding_pause", encode(&pause)?);
    }
    if let Some(replacement) = preceding_replacement {
        seal.insert("preceding_replacement", encode(&replacement)?);
    }
    let child_event_count = deleted_agent_ids
        .len()
        .checked_add(removed_workspace_ids.len())
        .ok_or_else(|| corrupt("retirement event count overflow"))?;
    let event_count = child_event_count
        .checked_add(1)
        .and_then(|count| i64::try_from(count).ok())
        .ok_or_else(|| corrupt("retirement event count overflow"))?;

    let mut kinds = Vec::with_capacity(child_event_count + 1);
    for agent_id in deleted_agent_ids {
        kinds.push(SandboxEventKind::AgentDeleted { agent_id });
    }
    for workspace_id in removed_workspace_ids {
        kinds.push(SandboxEventKind::WorkspaceRemoved { workspace_id });
    }
    kinds.push(SandboxEventKind::StatusChanged {
        from: previous_status,
        to: layer2_core::sandbox::SandboxStatus::Retiring,
    });
    let folded_claim = folded_claim.map(|folded| FoldedClaim {
        claim: folded.claim,
        encode_outcome: folded.encode_outcome,
    });

    if let Some(deferred) = deferred_parent {
        return finish_merged_seal(
            store,
            tx,
            MergedFinishInput {
                deferred,
                receipt,
                now,
                seal,
                debts,
                no_effect,
                event_count,
                kinds,
                agent_writes,
                workspace_writes,
                debt_writes,
                settlements,
                prefetched_command_settlement: prefetch.command_settlement,
                prefetched_usage: prefetch.sandbox_usage,
                folded_claim,
                previous_revision,
            },
        )
        .await;
    }

    finish_unmerged_seal(
        store,
        tx,
        UnmergedFinishInput {
            receipt,
            now,
            seal,
            debts,
            no_effect,
            child_event_count,
            event_count,
            kinds,
            agent_writes,
            workspace_writes,
            debt_writes,
            settlements,
            prefetched_command_settlement: prefetch.command_settlement,
            prefetched_usage: prefetch.sandbox_usage,
            folded_claim,
            previous_revision,
        },
    )
    .await
}
