//! Merged single-`bulk_write` execution for the normal retirement seal path,
//! plus the unmerged slow-path fallback when migrated U4 debt advances `op_fence`.

use cma_core_store::guarded::lifecycle_admission_filter;
use cma_core_store::operation_claims::{
    folded_retirement::{completed_claim_document, FoldedClaim},
    OPERATIONS as OPERATION_CLAIMS,
};
use layer2_core::sandbox::{Sandbox, SandboxEvent, SandboxEventKind};
use layer2_core::SubjectId;
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::ReturnDocument;
use mongodb::{ClientSession, Namespace};

use super::*;
use crate::sandbox::native_retire::RetirementOutcome;
use crate::store::native_retirement_action::batch_close::{
    finish_owned_agents_budget_settlement, plan_owned_agents_settlement, settle_owned_agents,
    OwnedAgentSettlement,
};
use crate::store::native_retirement_action::bulk_batch::{
    RetirementWriteBatch, WriteCheck, WriteErrorClass,
};
use crate::store::outbox_debts::{ExpectedDebtGroups, RetirementNoEffectProof};
use crate::store::sandbox_usage::{plan_lifecycle_events_for_sandbox, UsageStateWrite};
use crate::store::schema::DOCUMENT_SCHEMA_VERSION;
use cma_core_store::sandbox_storage::retirement_prefetch::PrefetchedCommandSettlement;

pub(super) struct DeferredParentWrite {
    pub owner: SubjectId,
    pub previous_status: SandboxStatus,
    pub admission_guard: Document,
    pub current_fence: Option<u64>,
    pub previous_seq: i64,
    pub set_fields: Document,
    pub unset_fields: Document,
    pub retiring_sandbox: Sandbox,
}

pub(super) struct MergedFinishInput<'a> {
    pub deferred: DeferredParentWrite,
    pub receipt: RetirementReceipt,
    pub now: String,
    pub seal: Document,
    pub debts: ExpectedDebtGroups,
    pub no_effect: Vec<RetirementNoEffectProof>,
    pub event_count: i64,
    pub kinds: Vec<SandboxEventKind>,
    pub agent_writes: RetirementWriteBatch,
    pub workspace_writes: RetirementWriteBatch,
    pub debt_writes: RetirementWriteBatch,
    pub settlements: Vec<OwnedAgentSettlement>,
    pub prefetched_command_settlement: Option<PrefetchedCommandSettlement>,
    pub prefetched_usage: Option<Option<Document>>,
    pub folded_claim: Option<FoldedClaim<'a>>,
}

pub(super) struct UnmergedFinishInput<'a> {
    pub receipt: RetirementReceipt,
    pub now: String,
    pub seal: Document,
    pub debts: ExpectedDebtGroups,
    pub no_effect: Vec<RetirementNoEffectProof>,
    pub child_event_count: usize,
    pub event_count: i64,
    pub kinds: Vec<SandboxEventKind>,
    pub agent_writes: RetirementWriteBatch,
    pub workspace_writes: RetirementWriteBatch,
    pub debt_writes: RetirementWriteBatch,
    pub settlements: Vec<OwnedAgentSettlement>,
    pub prefetched_command_settlement: Option<PrefetchedCommandSettlement>,
    pub prefetched_usage: Option<Option<Document>>,
    pub folded_claim: Option<FoldedClaim<'a>>,
}

/// Merge the parent preemption and retirement seal into ONE `sandboxes.update_one`
/// and execute every write across all collections in ONE ordered MongoDB 8.0
/// `client.bulk_write`, returning the in-memory post-retire `Sandbox` and any
/// atomically encoded `operation_claims` replay bytes.
pub(super) async fn finish_merged_seal(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    input: MergedFinishInput<'_>,
) -> Result<(RetirementOutcome, Sandbox, Option<Vec<u8>>), ApplyError> {
    let MergedFinishInput {
        mut deferred,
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
        prefetched_command_settlement,
        prefetched_usage,
        folded_claim,
    } = input;

    if deferred.previous_seq < 0 || deferred.previous_seq > i64::MAX - event_count {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    let first_seq = u64::try_from(deferred.previous_seq)
        .map_err(corrupt)?
        .checked_add(1)
        .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
    deferred.set_fields.insert(SEAL, seal);
    deferred.set_fields.insert(EXPECTED_DEBTS, encode(&debts)?);
    deferred.set_fields.insert(
        "retirement_no_effect_proofs",
        mongodb::bson::serialize_to_bson(&no_effect).map_err(corrupt)?,
    );
    let mut guard = deferred.admission_guard;
    guard.extend(doc! {
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "last_seq": { "$eq": deferred.previous_seq, "$type": ["int", "long"] },
    });
    let parent_filter = lifecycle_admission_filter(
        receipt.sandbox_id.as_str(),
        deferred.current_fence,
        deferred.previous_status.as_str(),
        crate::store::work_schema::query(guard),
    )
    .map_err(guard_error)?;
    let parent_mutation = doc! {
        "$set": deferred.set_fields,
        "$unset": deferred.unset_fields,
        "$inc": { "last_seq": event_count },
    };

    let mut events = Vec::with_capacity(kinds.len());
    let mut event_docs = Vec::with_capacity(kinds.len());
    for (offset, kind) in kinds.into_iter().enumerate() {
        let seq = first_seq
            .checked_add(offset as u64)
            .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
        let event = SandboxEvent {
            sandbox_id: receipt.sandbox_id.clone(),
            seq,
            appended_at: now.clone(),
            kind,
        };
        event_docs.push(
            crate::store::sandbox_events::event_document(&event).map_err(ApplyError::Domain)?,
        );
        events.push(event);
    }

    let planned_usage = plan_lifecycle_events_for_sandbox(
        store,
        tx,
        &deferred.retiring_sandbox,
        &events,
        None,
        prefetched_usage,
    )
    .await?;

    let mut batch = RetirementWriteBatch::with_capacity(20);
    // Preserve exact lock acquisition order: owner admissions -> parent ->
    // children -> outbox debts -> sandbox events -> usage state & events ->
    // unfinished command settlement -> operation claim.
    batch.push_update_one(
        store.sandbox_admissions.namespace(),
        doc! { "_id": deferred.owner.as_str() },
        doc! {
            "$inc": { "fence": 1_i64 },
            "$setOnInsert": { "document_schema_version": DOCUMENT_SCHEMA_VERSION },
        },
        true,
        WriteCheck::None,
        WriteErrorClass::Default,
    );
    batch.push_update_one(
        store.sandboxes.namespace(),
        parent_filter,
        parent_mutation,
        false,
        WriteCheck::MatchedOne,
        WriteErrorClass::Default,
    );
    batch.extend(agent_writes);
    batch.extend(workspace_writes);
    batch.extend(debt_writes);
    for doc in event_docs {
        batch.push_insert(
            store.sandbox_events.namespace(),
            doc,
            WriteErrorClass::SandboxEvent,
        );
    }
    if let Some(planned) = &planned_usage {
        match &planned.state_write {
            UsageStateWrite::Insert(doc) => {
                batch.push_insert(
                    store.sandbox_usage.namespace(),
                    doc.clone(),
                    WriteErrorClass::Default,
                );
            }
            UsageStateWrite::Replace { filter, document } => {
                batch.push_replace_one(
                    store.sandbox_usage.namespace(),
                    filter.clone(),
                    document.clone(),
                    false,
                    WriteCheck::MatchedOne,
                    WriteErrorClass::Default,
                );
            }
        }
        for doc in &planned.event_docs {
            batch.push_insert(
                store.sandbox_usage_events.namespace(),
                doc.clone(),
                WriteErrorClass::Default,
            );
        }
    }
    let planned_budgets = plan_owned_agents_settlement(
        store,
        tx,
        &settlements,
        &now,
        prefetched_command_settlement,
        &mut batch,
    )
    .await?;
    let encoded_outcome = if let Some(folded) = folded_claim {
        let encoded =
            (folded.encode_outcome)(&deferred.retiring_sandbox).map_err(ApplyError::Domain)?;
        let claim_doc = completed_claim_document(folded.claim, encoded.clone())?;
        batch.push_insert(
            Namespace::new(&store.sandboxes.namespace().db, OPERATION_CLAIMS),
            claim_doc,
            WriteErrorClass::OperationClaim,
        );
        Some(encoded)
    } else {
        None
    };
    batch.execute(&store.client, tx).await?;
    finish_owned_agents_budget_settlement(store, tx, &settlements, &now, planned_budgets).await?;
    if let (Some(capture), Some(planned)) = (&store.usage_capture, &planned_usage) {
        for (state, event) in &planned.emitted {
            capture
                .record(tx, state, event, &deferred.retiring_sandbox)
                .await?;
        }
    }
    Ok((
        RetirementOutcome::Sealed(receipt),
        deferred.retiring_sandbox,
        encoded_outcome,
    ))
}

pub(super) async fn finish_unmerged_seal(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    input: UnmergedFinishInput<'_>,
) -> Result<(RetirementOutcome, Sandbox, Option<Vec<u8>>), ApplyError> {
    let UnmergedFinishInput {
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
        prefetched_command_settlement,
        prefetched_usage,
        folded_claim,
    } = input;

    let mut child_batch = RetirementWriteBatch::default();
    child_batch.extend(agent_writes);
    child_batch.extend(workspace_writes);
    child_batch.extend(debt_writes);
    child_batch.execute(&store.client, tx).await?;
    settle_owned_agents(store, tx, &settlements, &now, prefetched_command_settlement).await?;

    let filter = lifecycle_admission_filter(
        receipt.sandbox_id.as_str(),
        Some(receipt.op_fence),
        SandboxStatus::Retiring.as_str(),
        crate::store::work_schema::query(doc! {
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "last_seq": { "$type": ["int", "long"], "$gte": 0_i64, "$lte": i64::MAX - event_count },
        }),
    )
    .map_err(guard_error)?;
    let mutation = doc! {
        "$set": {
            SEAL: seal,
            EXPECTED_DEBTS: encode(&debts)?,
            "retirement_no_effect_proofs": mongodb::bson::serialize_to_bson(&no_effect)
                .map_err(corrupt)?,
        },
        "$inc": { "last_seq": event_count },
    };
    let updated = store
        .sandboxes
        .find_one_and_update(filter, mutation)
        .return_document(ReturnDocument::After)
        .comment(Bson::from("lifecycle.transition"))
        .session(&mut *tx)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    let final_seq = updated
        .get_i64("last_seq")
        .map_err(corrupt)
        .and_then(|seq| {
            crate::store::sandbox_mongo::unsigned(seq, "sandbox event sequence").map_err(corrupt)
        })?;
    let first_seq = final_seq
        .checked_sub(child_event_count as u64)
        .filter(|seq| *seq > 0)
        .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
    let sandbox = crate::store::sandbox_events::append_after_sandbox_update(
        store,
        tx,
        &updated,
        &receipt.sandbox_id,
        first_seq,
        &now,
        kinds,
        prefetched_usage,
    )
    .await?;
    let encoded_outcome = if let Some(folded) = folded_claim {
        let encoded = (folded.encode_outcome)(&sandbox).map_err(ApplyError::Domain)?;
        store
            .core()
            .insert_completed_claim(tx, folded.claim, encoded.clone())
            .await?;
        Some(encoded)
    } else {
        None
    };
    Ok((RetirementOutcome::Sealed(receipt), sandbox, encoded_outcome))
}
