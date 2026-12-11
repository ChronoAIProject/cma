//! Single-`bulk_write` 2-RTT fast paths for Warm Pool v2 Txn-1 and Txn-2.
//! Any mismatch aborts with zero partial state so the sequential path handles it.

use cma_am_mongo_primitives::guarded::lifecycle_admission_filter;
use cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS;
use layer2_core::{
    warm_pool::{PoolClaimLease, WarmPoolStatus, SYSTEM_WARM_POOL_OWNER_ID},
    CompensationDebtKind, OutboxStatus, SubjectId,
};
use mongodb::{
    bson::{doc, Bson, Document},
    error::{ErrorKind, UNKNOWN_TRANSACTION_COMMIT_RESULT},
    options::{DeleteOneModel, InsertOneModel, UpdateOneModel, WriteModel},
    Namespace,
};

use super::{
    super::{
        adapter_contract::DetachedHomeAuthority,
        detached_home::{V2ClaimGuardRecord, DETACHED_AUTHORITY},
        documents::encode_claim_lease,
        ClaimGuardReceipt, MongoWarmPoolV2Store, WarmPoolV2StoreError,
    },
    claim_custody::claim_guard_sandbox_predicate_and_update,
};
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::{
    outbox_debts::{DebtResource, Origin, PoolClaimCleanupPayload, POOL_CLAIM_ADOPTED_EVIDENCE},
    sandbox_mongo::is_transient,
};

const COMMAND_NOT_FOUND: i32 = 59;
const DUPLICATE_KEY: i32 = 11_000;

pub(super) struct GuardClaimParams<'a> {
    pub(super) pool_id: &'a str,
    pub(super) claim_key: &'a str,
    pub(super) claim_name: &'a str,
    pub(super) origin: &'a Origin,
    pub(super) is_prepared_refill: bool,
    pub(super) allow_cold_fallback_activation: bool,
    pub(super) now_ms: i64,
}

fn fresh_claim_filter(params: &GuardClaimParams<'_>) -> Document {
    let mut filter = doc! {"_id":params.pool_id, "status":WarmPoolStatus::Active.as_str()};
    let enabled = doc! {"mode":"lane_default", "target_replicas":{"$gt":0_i64}};
    if params.is_prepared_refill {
        filter.extend(enabled);
    } else {
        filter.insert("$or", vec![enabled, doc! {"mode":"on_demand_cold"}]);
    }
    filter
}

impl GuardClaimParams<'_> {
    pub(super) fn receipt(
        &self,
        debt_key: String,
        replayed: bool,
        promoted: bool,
    ) -> ClaimGuardReceipt {
        ClaimGuardReceipt {
            claim_key: self.claim_key.to_owned(),
            claim_name: self.claim_name.to_owned(),
            pool_id: self.pool_id.to_owned(),
            debt_key,
            op_id: self.origin.op_id.clone(),
            op_fence: self.origin.op_fence,
            replayed,
            promoted_from_preparing: promoted,
        }
    }
}

impl MongoWarmPoolV2Store {
    fn pool_txn_lock(&self, pool_id: &str) -> std::sync::Arc<tokio::sync::Mutex<()>> {
        let mut guard = self
            .pool_txn_locks
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        if let Some(lock) = guard.get(pool_id) {
            return std::sync::Arc::clone(lock);
        }
        if guard.len() > 256 {
            guard.retain(|_, lock| std::sync::Arc::strong_count(lock) > 1);
        }
        let lock = std::sync::Arc::new(tokio::sync::Mutex::new(()));
        guard.insert(pool_id.to_owned(), std::sync::Arc::clone(&lock));
        lock
    }

    /// Speculative 2-RTT Txn-1 for Op 1B fresh active claims.
    pub(super) async fn try_fast_select_pool_and_guard_claim(
        &self,
        ctx: &OperationContext,
        owner_id: &SubjectId,
        fence: &Document,
        guard_record: &V2ClaimGuardRecord,
        params: &GuardClaimParams<'_>,
    ) -> Result<Option<ClaimGuardReceipt>, WarmPoolV2StoreError> {
        self.try_fast_guard_claim_inner(params, || {
            let (mut predicate, mut mutation) =
                claim_guard_sandbox_predicate_and_update(owner_id, fence, guard_record)?;
            let folded = fold_work_fence(ctx.sandbox_id.as_str(), &mut predicate, &mut mutation);
            let filter = lifecycle_admission_filter(
                ctx.sandbox_id.as_str(),
                Some(ctx.lease.op_fence),
                "provisioning",
                predicate,
            )?;
            let write = UpdateOneModel::builder()
                .namespace(self.sandboxes.namespace())
                .filter(filter)
                .update(mutation)
                .build()
                .into();
            Ok(Some((write, folded)))
        })
        .await
    }

    /// Speculative 2-RTT Txn-1 for fresh active claims (Op 1B or prepared refill).
    pub(super) async fn try_fast_guard_claim(
        &self,
        sandbox_write: Option<WriteModel>,
        params: &GuardClaimParams<'_>,
    ) -> Result<Option<ClaimGuardReceipt>, WarmPoolV2StoreError> {
        if sandbox_write
            .as_ref()
            .is_some_and(|w| !matches!(w, WriteModel::UpdateOne(_)))
        {
            return Ok(None);
        }
        self.try_fast_guard_claim_inner(params, || Ok(sandbox_write.clone().map(|w| (w, false))))
            .await
    }

    async fn try_fast_guard_claim_inner<F>(
        &self,
        params: &GuardClaimParams<'_>,
        mut build_sandbox: F,
    ) -> Result<Option<ClaimGuardReceipt>, WarmPoolV2StoreError>
    where
        F: FnMut() -> Result<Option<(WriteModel, bool)>, WarmPoolV2StoreError>,
    {
        let mut build =
            || -> Result<Option<(String, Vec<WriteModel>, bool, i64)>, WarmPoolV2StoreError> {
                let Some((debt_key, mut debt_doc, lease_doc)) = build_fast_claim_docs(params)
                else {
                    return Ok(None);
                };
                if let Some(creator) = self.claim_guard_creator(params.is_prepared_refill) {
                    debt_doc.insert("refill_creator", creator);
                }
                let sandbox = build_sandbox()?;
                let outbox_ns = Namespace::new(self.claim_leases.namespace().db, OUTBOX_DEBTS);
                let mut models = Vec::with_capacity(if sandbox.is_some() { 4 } else { 3 });
                // Mutate the shared warm_pool_targets_v2 doc first so any cross-replica
                // WriteConflict fails fast before writing/rolling back sandboxes/outbox/leases.
                models.push(
                    UpdateOneModel::builder()
                        .namespace(self.targets.namespace())
                        .filter(fresh_claim_filter(params))
                        .update(doc! {
                            "$inc": { "active_claims": 1_i64 },
                            "$set": { "updated_at_ms": params.now_ms },
                        })
                        .build()
                        .into(),
                );
                let (expected_updates, folded_work_fence) = match sandbox {
                    Some((write, folded)) => {
                        models.push(write);
                        (2_i64, folded)
                    }
                    None => (1_i64, false),
                };
                models.push(
                    InsertOneModel::builder()
                        .namespace(self.claim_leases.namespace())
                        .document(lease_doc)
                        .build()
                        .into(),
                );
                models.push(
                    InsertOneModel::builder()
                        .namespace(outbox_ns)
                        .document(debt_doc)
                        .build()
                        .into(),
                );
                Ok(Some((
                    debt_key,
                    models,
                    folded_work_fence,
                    expected_updates,
                )))
            };
        let Some((debt_key, first, folded_work_fence, expected_updates)) = build()? else {
            return Ok(None);
        };
        let mut first_models = Some(first);
        let debt_key_ref = &debt_key;
        let _pool_guard = self.pool_txn_lock(params.pool_id).lock_owned().await;

        self.run_snapshot_tx_fast(folded_work_fence, |tx, _| {
            let models = match first_models.take() {
                Some(models) => Ok(Some(models)),
                None => build().map(|built| built.map(|(_, models, _, _)| models)),
            };
            Box::pin(async move {
                let Some(models) = models? else {
                    return Ok(None);
                };
                match self
                    .client
                    .bulk_write(models)
                    .ordered(true)
                    .session(&mut *tx)
                    .await
                {
                    Ok(summary) => {
                        // Each UpdateOneModel matches <=1 doc and each InsertOneModel inserts <=1.
                        if summary.matched_count == expected_updates && summary.inserted_count == 2
                        {
                            Ok(Some(params.receipt(debt_key_ref.clone(), false, false)))
                        } else {
                            Ok(None)
                        }
                    }
                    Err(error) if is_bulk_write_claim_fallback(&error) => Ok(None),
                    Err(error) => Err(WarmPoolV2StoreError::Mongo(error)),
                }
            })
        })
        .await
    }

    /// Speculative 2-RTT Txn-2 for steady-state adoption and detach.
    pub(super) async fn try_fast_commit_adoption_and_detach(
        &self,
        claim_key: &str,
        debt_key: &str,
        sandbox_ctx: &OperationContext,
        authority: &DetachedHomeAuthority,
        now_ms: i64,
    ) -> Result<Option<String>, WarmPoolV2StoreError> {
        if !is_valid_nonempty(debt_key) || !is_valid_nonempty(&authority.pool_id) {
            return Ok(None);
        }
        let build = || -> Result<(Vec<WriteModel>, bool), WarmPoolV2StoreError> {
            let mut predicate = super::claim_custody::cold_claim_fence(sandbox_ctx)?;
            let authority_doc = mongodb::bson::serialize_to_document(authority)
                .map_err(|_| WarmPoolV2StoreError::Invalid("detached_home_authority"))?;
            let mut mutation = doc! { "$set": { DETACHED_AUTHORITY: authority_doc } };
            let folded = fold_work_fence(
                sandbox_ctx.sandbox_id.as_str(),
                &mut predicate,
                &mut mutation,
            );
            let sandbox_filter = lifecycle_admission_filter(
                sandbox_ctx.sandbox_id.as_str(),
                Some(sandbox_ctx.lease.op_fence),
                "provisioning",
                predicate,
            )?;
            let outbox_ns = Namespace::new(self.claim_leases.namespace().db, OUTBOX_DEBTS);
            let models: Vec<WriteModel> = vec![
                // Mutate the shared warm_pool_targets_v2 doc first so cross-replica conflicts
                // abort immediately without rolling back the 4KB sandboxes write. Requiring
                // steady-state Active (`target_replicas > 0, idle_ttl_ms == null`) also proves
                // the reconciler has no transition to run, letting callers skip no-op wakes;
                // draining, scale-to-zero, and cold-TTL pools fall back and still wake.
                UpdateOneModel::builder()
                    .namespace(self.targets.namespace())
                    .filter(doc! {
                        "_id": &authority.pool_id,
                        "status": WarmPoolStatus::Active.as_str(),
                        "target_replicas": { "$gt": 0_i64 },
                        "idle_ttl_ms": Bson::Null,
                        "active_claims": { "$gte": 1_i64 },
                    })
                    .update(doc! {
                        "$inc": { "active_claims": -1_i64 },
                        "$set": {
                            "last_detached_at_ms": now_ms,
                            "updated_at_ms": now_ms,
                        },
                    })
                    .build()
                    .into(),
                UpdateOneModel::builder()
                    .namespace(self.sandboxes.namespace())
                    .filter(sandbox_filter)
                    .update(mutation)
                    .build()
                    .into(),
                UpdateOneModel::builder()
                    .namespace(outbox_ns)
                    .filter(doc! {
                        "_id": debt_key,
                        "kind": CompensationDebtKind::PoolClaimCleanup.as_str(),
                        "status": OutboxStatus::GuardPending.as_str(),
                    })
                    .update(doc! {
                        "$set": {
                            "status": OutboxStatus::Settled.as_str(),
                            "settlement": {
                                "at_ms": now_ms,
                                "evidence_id": POOL_CLAIM_ADOPTED_EVIDENCE,
                            },
                        }
                    })
                    .build()
                    .into(),
                DeleteOneModel::builder()
                    .namespace(self.claim_leases.namespace())
                    .filter(doc! { "_id": claim_key, "pool_id": &authority.pool_id })
                    .build()
                    .into(),
            ];
            Ok((models, folded))
        };
        let (first, folded_work_fence) = build()?;
        let mut first_models = Some(first);
        let pool_id = authority.pool_id.as_str();
        let _pool_guard = self.pool_txn_lock(pool_id).lock_owned().await;

        self.run_snapshot_tx_fast(folded_work_fence, |tx, _| {
            let models = match first_models.take() {
                Some(models) => Ok(models),
                None => build().map(|(models, _)| models),
            };
            Box::pin(async move {
                let models = models?;
                match self
                    .client
                    .bulk_write(models)
                    .ordered(true)
                    .session(&mut *tx)
                    .await
                {
                    Ok(summary) => {
                        // Three non-upsert UpdateOneModels and one DeleteOneModel.
                        if summary.matched_count == 3 && summary.deleted_count == 1 {
                            Ok(Some(pool_id.to_owned()))
                        } else {
                            Ok(None)
                        }
                    }
                    Err(error) if is_bulk_write_unsupported(&error) => Ok(None),
                    Err(error) => Err(WarmPoolV2StoreError::Mongo(error)),
                }
            })
        })
        .await
    }
}

fn fold_work_fence(sandbox_id: &str, predicate: &mut Document, mutation: &mut Document) -> bool {
    let Some(work_fence) = crate::store::work_publication::folded_sandbox_fence(sandbox_id) else {
        return false;
    };
    let prev = std::mem::take(predicate);
    *predicate = doc! { "$and": [prev, work_fence] };
    mutation.insert("$inc", doc! { "work_publication_fence": 1_i64 });
    true
}

fn is_valid_nonempty(value: &str) -> bool {
    !value.trim().is_empty() && !value.chars().any(char::is_control)
}

fn build_fast_claim_docs(params: &GuardClaimParams<'_>) -> Option<(String, Document, Document)> {
    let origin = params.origin;
    if !matches!(&origin.resource, DebtResource::Sandbox(id) if id == &origin.sandbox_id)
        || origin.op_fence == 0
        || origin.write_fence < origin.op_fence
        || i64::try_from(origin.write_fence).is_err()
        || (params.is_prepared_refill && origin.owner_id.as_str() != SYSTEM_WARM_POOL_OWNER_ID)
    {
        return None;
    }
    for value in [
        origin.sandbox_id.as_str(),
        origin.owner_id.as_str(),
        origin.op_id.as_str(),
        params.claim_key,
        params.pool_id,
        params.claim_name,
    ] {
        if !is_valid_nonempty(value) {
            return None;
        }
    }
    let op_fence = i64::try_from(origin.op_fence).ok()?;
    let payload = PoolClaimCleanupPayload {
        claim_key: params.claim_key.to_owned(),
        pool_id: params.pool_id.to_owned(),
        claim_name: params.claim_name.to_owned(),
        sandbox_id: origin.sandbox_id.as_str().to_owned(),
        is_prepared_refill: params.is_prepared_refill,
        claim_uid: None,
        last_known_sandbox_name: None,
        last_known_sandbox_uid: None,
        last_known_pvc_uid: None,
    };
    let payload_doc = mongodb::bson::serialize_to_document(&payload).ok()?;
    let debt_key = origin.debt_key(CompensationDebtKind::PoolClaimCleanup);
    let debt_doc = doc! {
        "_id": &debt_key,
        "debt_key": &debt_key,
        "kind": CompensationDebtKind::PoolClaimCleanup.as_str(),
        "resource_kind": "sandbox",
        "resource_id": origin.sandbox_id.as_str(),
        "sandbox_id": origin.sandbox_id.as_str(),
        "owner_id": origin.owner_id.as_str(),
        "op_id": &origin.op_id,
        "op_fence": op_fence,
        "shard_id": i32::from(origin.shard_id()),
        "payload": payload_doc,
        "status": OutboxStatus::GuardPending.as_str(),
        "created_at_ms": params.now_ms,
        "next_attempt_at_ms": params.now_ms,
        "attempts": 0_i64,
    };
    let lease = PoolClaimLease {
        claim_key: params.claim_key.to_owned(),
        pool_id: params.pool_id.to_owned(),
        sandbox_id: origin.sandbox_id.as_str().to_owned(),
        owner_id: origin.owner_id.as_str().to_owned(),
        claim_name: params.claim_name.to_owned(),
        op_id: origin.op_id.clone(),
        op_fence: origin.op_fence,
        created_at_ms: params.now_ms,
    };
    let lease_doc = encode_claim_lease(&lease).ok()?;
    Some((debt_key, debt_doc, lease_doc))
}

fn is_bulk_write_unsupported(error: &mongodb::error::Error) -> bool {
    matches!(
        error.kind.as_ref(),
        ErrorKind::IncompatibleServer { .. }
            | ErrorKind::Command(mongodb::error::CommandError {
                code: COMMAND_NOT_FOUND,
                ..
            })
    )
}

fn is_bulk_write_claim_fallback(error: &mongodb::error::Error) -> bool {
    if is_bulk_write_unsupported(error) {
        return true;
    }
    if error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT) || is_transient(error) {
        return false;
    }
    matches!(
        error.kind.as_ref(),
        ErrorKind::BulkWrite(bulk)
            if bulk.write_concern_errors.is_empty()
                && !bulk.write_errors.is_empty()
                && bulk
                    .write_errors
                    .values()
                    .any(|write| write.code == DUPLICATE_KEY)
    )
}

#[cfg(test)]
#[path = "claim_txns_fast_tests.rs"]
mod tests;
