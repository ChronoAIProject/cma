use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::outbox_debts::{
    DebtResource, Origin, PoolClaimCleanupPayload, RollbackClaimGuardState,
};
use crate::store::sandbox_admission::atomic_create::{
    cold_allocation_dispatch, cold_allocation_dispatch_forms, journaled_cold_allocation_dispatch,
};
use crate::store::warm_pools_v2::detached_home::{
    V2ClaimGuardRecord, DETACHED_AUTHORITY, V2_CLAIM_GUARD,
};
use crate::store::warm_pools_v2::layer3_bridge::normalize_k8s_claim_name;
use crate::store::work_schema::sandbox_phase_filter;
use crate::store::MongoSandboxStore;
use cma_service_migrations::{atomic_lifecycle::OUTBOX_DEBTS, warm_pool_v2::POOL_CLAIM_LEASES};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::{CompensationDebtKind, SubjectId};
use mongodb::bson::{self, doc, Document};
use mongodb::options::{ReadConcern, ReadPreference};

#[derive(Clone, Copy, PartialEq, Eq)]
enum ColdAllocation {
    Undispatched,
    Recorded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum V2ClaimPostFinality {
    /// Journaled Create never recorded a Claim POST before Phase R fenced dispatch.
    Unsent,
    /// Provider definitively refused the original Claim POST (4xx).
    Refused,
    /// Original Claim POST observed this exact Kubernetes Claim UID.
    Observed { claim_uid: String },
    /// Plain allocation marker or unresolved Claim POST; 404 alone cannot prove absence.
    Ambiguous,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct V2ClaimGuardRollback {
    pub(crate) guard: V2ClaimGuardRecord,
    pub(crate) post_finality: V2ClaimPostFinality,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum V2ExecutingHomeRecovery {
    Detached(Box<crate::store::warm_pools_v2::adapter_contract::DetachedHomeAuthority>),
    GuardedPool(String),
}

impl MongoSandboxStore {
    /// Qualify the exact cold operation for its first provider dispatch or undispatched rollback.
    pub(crate) async fn confirm_unbound_cold_create(
        &self,
        ctx: &OperationContext,
    ) -> Result<bool, SandboxStoreError> {
        if ctx.lease.phase == OpExecPhase::FencingRollback {
            if ctx.owner_epoch == 0 || cold_allocation_dispatch(ctx).is_err() {
                return Ok(false);
            }
            return self.confirm_undispatched_create_rollback(ctx).await;
        }
        Ok(self.read_unbound_cold_allocation(ctx).await? == Some(ColdAllocation::Undispatched))
    }

    /// Enter provider reconciliation for an exact recorded allocation while the executing claim lives.
    pub(crate) async fn confirm_recorded_cold_allocation(
        &self,
        ctx: &OperationContext,
    ) -> Result<bool, SandboxStoreError> {
        Ok(self.read_unbound_cold_allocation(ctx).await? == Some(ColdAllocation::Recorded))
    }

    pub(crate) async fn has_journaled_cold_allocation(
        &self,
        ctx: &OperationContext,
    ) -> Result<bool, SandboxStoreError> {
        self.confirm_journaled_create(ctx, doc! {}).await
    }

    pub(crate) async fn confirm_unsent_journaled_create(
        &self,
        ctx: &OperationContext,
    ) -> Result<bool, SandboxStoreError> {
        if ctx.lease.phase != OpExecPhase::FencingRollback {
            return Ok(false);
        }
        let marker = journaled_cold_allocation_dispatch(ctx)?;
        let phase = sandbox_phase_filter("provisioning", ctx, ctx.lease.phase, true)?;
        let Some(row) = self
            .sandboxes
            .find_one(doc! { "$and": [
                phase,
                doc! { "$expr": { "$and": [
                    { "$eq": ["$op_create_allocation_dispatch", { "$literal": marker }] },
                    { "$eq": [{ "$type": "$op_create_provider_posts" }, "missing"] },
                    { "$eq": [{ "$type": format!("${V2_CLAIM_GUARD}") }, "missing"] },
                    { "$eq": [{ "$type": format!("${DETACHED_AUTHORITY}") }, "missing"] },
                    { "$in": [{ "$type": "$record.runtime" }, ["missing", "null"]] },
                    { "$in": [{ "$type": "$record.lifecycle.home.native_pool.claim" }, ["missing", "null"]] },
                ] } },
            ] })
            .projection(doc! { "_id": 1, "owner": 1 })
            .read_concern(ReadConcern::linearizable())
            .max_time(std::time::Duration::from_secs(2))
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        else {
            return Ok(false);
        };
        let owner_id = row
            .get_str("owner")
            .map_err(|_| SandboxStoreError::Corrupt("sandbox owner missing".into()))?;
        // Never mistake a pre-upgrade PoolClaimCleanup guard or claim lease for an unsent POST.
        if self
            .has_existing_v2_claim_guard_or_lease(ctx, owner_id)
            .await?
        {
            return Ok(false);
        }
        Ok(true)
    }

    pub(in crate::store) async fn has_existing_v2_claim_guard_or_lease(
        &self,
        ctx: &OperationContext,
        owner_id: &str,
    ) -> Result<bool, SandboxStoreError> {
        let claim_key = ctx.keys().pool_claim_lease_key();
        let debt_key = v2_claim_debt_key(ctx, owner_id)?;
        let db = self.client.database(&self.sandboxes.namespace().db);
        let lease_exists = db
            .collection::<Document>(POOL_CLAIM_LEASES)
            .find_one(doc! { "_id": claim_key.as_str() })
            .projection(doc! { "_id": 1 })
            .selection_criteria(ReadPreference::Primary.into())
            .read_concern(ReadConcern::majority())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .is_some();
        if lease_exists {
            return Ok(true);
        }
        let guard_exists = db
            .collection::<Document>(OUTBOX_DEBTS)
            .find_one(doc! {
                "$or": [
                    { "_id": &debt_key },
                    {
                        "sandbox_id": ctx.sandbox_id.as_str(),
                        "kind": CompensationDebtKind::PoolClaimCleanup.as_str(),
                        "payload.claim_key": claim_key.as_str(),
                    },
                ]
            })
            .projection(doc! { "_id": 1 })
            .selection_criteria(ReadPreference::Primary.into())
            .read_concern(ReadConcern::majority())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .is_some();
        Ok(guard_exists)
    }

    pub(crate) async fn read_executing_v2_home_recovery(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<V2ExecutingHomeRecovery>, SandboxStoreError> {
        if ctx.lease.op_kind != MajorOpKind::ProvisionSandbox
            || ctx.lease.phase != OpExecPhase::Executing
        {
            return Ok(None);
        }
        let phase = sandbox_phase_filter("provisioning", ctx, OpExecPhase::Executing, true)?;
        let Some(row) = self
            .sandboxes
            .find_one(phase)
            .projection(doc! { DETACHED_AUTHORITY: 1, V2_CLAIM_GUARD: 1 })
            .read_concern(ReadConcern::majority())
            .max_time(std::time::Duration::from_secs(2))
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        else {
            return Ok(None);
        };
        if let Ok(raw_authority) = row.get_document(DETACHED_AUTHORITY) {
            let authority =
                bson::deserialize_from_document(raw_authority.clone()).map_err(|_| {
                    SandboxStoreError::Corrupt("invalid v2 detached home authority".into())
                })?;
            return Ok(Some(V2ExecutingHomeRecovery::Detached(Box::new(authority))));
        }
        if let Ok(raw_guard) = row.get_document(V2_CLAIM_GUARD) {
            let guard: V2ClaimGuardRecord = bson::deserialize_from_document(raw_guard.clone())
                .map_err(|_| SandboxStoreError::Corrupt("invalid v2 claim guard record".into()))?;
            if guard.op_id == ctx.lease.op_id
                && guard.origin_fence == ctx.lease.originating_fence()
                && guard.runtime_generation == ctx.runtime_generation
                && guard.claim_key == ctx.keys().pool_claim_lease_key().as_str()
            {
                return Ok(Some(V2ExecutingHomeRecovery::GuardedPool(guard.pool_id)));
            }
        }
        Ok(None)
    }

    /// Read a pre-adoption v2 Claim guard for Phase R rollback (supports both
    /// plain and journaled allocation markers, plus pre-upgrade outbox guards)
    /// together with durable provider send finality.
    pub(crate) async fn read_v2_claim_guard_for_rollback(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<V2ClaimGuardRollback>, SandboxStoreError> {
        if ctx.lease.op_kind != MajorOpKind::ProvisionSandbox
            || ctx.lease.phase != OpExecPhase::FencingRollback
        {
            return Ok(None);
        }
        let forms = match cold_allocation_dispatch_forms(ctx) {
            Ok(forms) => forms,
            Err(SandboxStoreError::InvalidTransaction(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        let phase = sandbox_phase_filter("provisioning", ctx, OpExecPhase::FencingRollback, true)?;
        let Some(row) = self
            .sandboxes
            .find_one(doc! { "$and": [
                phase,
                doc! { DETACHED_AUTHORITY: { "$exists": false } },
                doc! { "$expr": { "$in": ["$op_create_allocation_dispatch", { "$literal": &forms }] } },
            ] })
            .projection(doc! {
                "owner": 1,
                V2_CLAIM_GUARD: 1,
                "op_create_allocation_dispatch": 1,
                "op_create_provider_posts.claim": 1,
            })
            .read_concern(ReadConcern::linearizable())
            .max_time(std::time::Duration::from_secs(2))
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        else {
            return Ok(None);
        };
        let (guard, pre_upgrade) = if let Ok(raw_guard) = row.get_document(V2_CLAIM_GUARD) {
            let guard: V2ClaimGuardRecord = bson::deserialize_from_document(raw_guard.clone())
                .map_err(|_| SandboxStoreError::Corrupt("invalid v2 claim guard record".into()))?;
            if guard.op_id != ctx.lease.op_id
                || guard.origin_fence != ctx.lease.originating_fence()
                || guard.runtime_generation != ctx.runtime_generation
                || guard.claim_key != ctx.keys().pool_claim_lease_key().as_str()
            {
                return Err(SandboxStoreError::Corrupt(
                    "v2 claim guard disagrees with Create operation".into(),
                ));
            }
            (guard, false)
        } else {
            // Recover an existing pre-upgrade PoolClaimCleanup guard from outbox_debts.
            let owner_id = row
                .get_str("owner")
                .map_err(|_| SandboxStoreError::Corrupt("sandbox owner missing".into()))?;
            let Some(recovered) = self
                .recover_pre_upgrade_v2_claim_guard(ctx, owner_id)
                .await?
            else {
                return Ok(None);
            };
            (recovered, true)
        };
        let journaled = row.get_document("op_create_allocation_dispatch").ok() == Some(&forms[1]);
        let post_finality = match row
            .get_document("op_create_provider_posts")
            .ok()
            .and_then(|posts| posts.get_document("claim").ok())
        {
            None if journaled && !pre_upgrade => V2ClaimPostFinality::Unsent,
            None => V2ClaimPostFinality::Ambiguous,
            Some(claim_post) if claim_post.get_bool("refused").ok() == Some(true) => {
                V2ClaimPostFinality::Refused
            }
            Some(claim_post) => match claim_post
                .get_document("object")
                .ok()
                .and_then(|obj| obj.get_str("uid").ok())
                .filter(|uid| !uid.is_empty())
            {
                Some(uid) => V2ClaimPostFinality::Observed {
                    claim_uid: uid.to_owned(),
                },
                None => V2ClaimPostFinality::Ambiguous,
            },
        };
        Ok(Some(V2ClaimGuardRollback {
            guard,
            post_finality,
        }))
    }

    async fn recover_pre_upgrade_v2_claim_guard(
        &self,
        ctx: &OperationContext,
        owner_id: &str,
    ) -> Result<Option<V2ClaimGuardRecord>, SandboxStoreError> {
        let claim_key = ctx.keys().pool_claim_lease_key();
        let debt_key = v2_claim_debt_key(ctx, owner_id)?;
        let db = self.client.database(&self.sandboxes.namespace().db);
        let Some(debt_row) = db
            .collection::<Document>(OUTBOX_DEBTS)
            .find_one(doc! {
                "_id": &debt_key,
                "kind": CompensationDebtKind::PoolClaimCleanup.as_str(),
                "sandbox_id": ctx.sandbox_id.as_str(),
            })
            .selection_criteria(ReadPreference::Primary.into())
            .read_concern(ReadConcern::majority())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        else {
            return Ok(None);
        };
        let payload_doc = debt_row.get_document("payload").map_err(|_| {
            SandboxStoreError::Corrupt("pre-upgrade pool claim guard payload missing".into())
        })?;
        let payload: PoolClaimCleanupPayload = bson::deserialize_from_document(payload_doc.clone())
            .map_err(|_| {
                SandboxStoreError::Corrupt("invalid pre-upgrade pool claim guard payload".into())
            })?;
        if payload.claim_key != claim_key.as_str()
            || payload.sandbox_id != ctx.sandbox_id.as_str()
            || payload.is_prepared_refill
        {
            return Err(SandboxStoreError::Corrupt(
                "pre-upgrade pool claim guard disagrees with Create operation".into(),
            ));
        }
        Ok(Some(V2ClaimGuardRecord {
            debt_key,
            claim_key: payload.claim_key,
            claim_name: payload.claim_name,
            pool_id: payload.pool_id,
            op_id: ctx.lease.op_id.clone(),
            origin_fence: ctx.lease.originating_fence(),
            runtime_generation: ctx.runtime_generation,
        }))
    }

    /// Activate the exact Phase R v2 Claim guard in a single fenced transaction
    /// and certify absence ONLY once cleanup is settled AND send finality holds.
    pub(crate) async fn fence_v2_claim_guard_rollback(
        &self,
        ctx: &OperationContext,
        rollback: &V2ClaimGuardRollback,
    ) -> Result<bool, SandboxStoreError> {
        let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
        let state = self
            .outbox_debts()
            .activate_and_check_rollback_pool_claim_guard(ctx, &rollback.guard, now_ms)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        match state {
            RollbackClaimGuardState::ActivatedPending | RollbackClaimGuardState::Pending => {
                self.notify_outbox_committed(&ctx.sandbox_id);
                Ok(false)
            }
            RollbackClaimGuardState::NotCurrent => Ok(false),
            RollbackClaimGuardState::Settled { evidence_id } => {
                let k8s_claim = normalize_k8s_claim_name(&rollback.guard.claim_name);
                let exact_uid_prefix = format!("k8s-claim-absent:{k8s_claim}:uid:");
                let certified = match &rollback.post_finality {
                    V2ClaimPostFinality::Unsent | V2ClaimPostFinality::Refused => true,
                    V2ClaimPostFinality::Observed { claim_uid } => {
                        evidence_id == format!("{exact_uid_prefix}{claim_uid}")
                    }
                    V2ClaimPostFinality::Ambiguous => evidence_id
                        .strip_prefix(&exact_uid_prefix)
                        .is_some_and(|uid| !uid.is_empty()),
                };
                Ok(certified)
            }
        }
    }

    async fn confirm_journaled_create(
        &self,
        ctx: &OperationContext,
        proof: Document,
    ) -> Result<bool, SandboxStoreError> {
        let marker = journaled_cold_allocation_dispatch(ctx)?;
        let phase = sandbox_phase_filter("provisioning", ctx, ctx.lease.phase, true)?;
        Ok(self
            .sandboxes
            .find_one(doc! {"$and": [
                phase,
                proof,
                {"$expr": {"$eq": ["$op_create_allocation_dispatch", {"$literal": marker}]}},
            ]})
            .projection(doc! {"_id": 1})
            .read_concern(ReadConcern::linearizable())
            .max_time(std::time::Duration::from_secs(2))
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .is_some())
    }

    async fn read_unbound_cold_allocation(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<ColdAllocation>, SandboxStoreError> {
        if ctx.owner_epoch == 0 || ctx.lease.phase != OpExecPhase::Executing {
            return Ok(None);
        }
        let markers = match cold_allocation_dispatch_forms(ctx) {
            Ok(marker) => marker,
            Err(SandboxStoreError::InvalidTransaction(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        let authority = sandbox_phase_filter("provisioning", ctx, OpExecPhase::Executing, true)?;
        let Some(row) = self
            .sandboxes
            .find_one(doc! { "$and": [
                authority,
                { "$expr": { "$in": [{ "$type": "$record.runtime" }, ["missing", "null"]] } },
            ] })
            .projection(doc! { "op_create_allocation_dispatch": 1 })
            .read_concern(ReadConcern::majority())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        else {
            return Ok(None);
        };
        qualify_marker(&row, &markers).map(Some)
    }
}

fn v2_claim_debt_key(ctx: &OperationContext, owner_id: &str) -> Result<String, SandboxStoreError> {
    if owner_id.is_empty() || ctx.lease.op_id.is_empty() || ctx.lease.originating_fence() == 0 {
        return Err(SandboxStoreError::Corrupt(
            "invalid v2 claim debt origin".into(),
        ));
    }
    let origin = Origin {
        resource: DebtResource::Sandbox(ctx.sandbox_id.clone()),
        sandbox_id: ctx.sandbox_id.clone(),
        owner_id: SubjectId::new(owner_id),
        op_id: ctx.lease.op_id.clone(),
        op_fence: ctx.lease.originating_fence(),
        write_fence: ctx.lease.op_fence,
    };
    Ok(origin.debt_key(CompensationDebtKind::PoolClaimCleanup))
}

fn qualify_marker(
    row: &Document,
    expected: &[Document; 2],
) -> Result<ColdAllocation, SandboxStoreError> {
    match row.get("op_create_allocation_dispatch") {
        None => Ok(ColdAllocation::Undispatched),
        Some(marker)
            if marker
                .as_document()
                .is_some_and(|marker| expected.contains(marker)) =>
        {
            Ok(ColdAllocation::Recorded)
        }
        Some(_) => Err(SandboxStoreError::Corrupt(
            "create allocation dispatch identity changed".into(),
        )),
    }
}
