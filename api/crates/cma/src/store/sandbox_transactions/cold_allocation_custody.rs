use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::outbox_debts::RollbackClaimGuardState;
use crate::store::sandbox_admission::atomic_create::{
    cold_allocation_dispatch, cold_allocation_dispatch_forms, journaled_cold_allocation_dispatch,
};
use crate::store::warm_pools_v2::detached_home::{
    V2ClaimGuardRecord, DETACHED_AUTHORITY, V2_CLAIM_GUARD,
};
use crate::store::warm_pools_v2::layer3_bridge::normalize_k8s_claim_name;
use crate::store::work_schema::sandbox_phase_filter;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{self, doc, Document};
use mongodb::options::ReadConcern;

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
        self.confirm_journaled_create(
            ctx,
            doc! {"$expr": {"$and": [
                {"$eq": [{"$type": "$op_create_provider_posts"}, "missing"]},
                {"$eq": [{"$type": format!("${V2_CLAIM_GUARD}")}, "missing"]},
                {"$eq": [{"$type": format!("${DETACHED_AUTHORITY}")}, "missing"]},
                {"$in": [{"$type": "$record.runtime"}, ["missing", "null"]]},
                {"$in": [{"$type": "$record.lifecycle.home.native_pool.claim"}, ["missing", "null"]]},
            ]}},
        )
        .await
    }

    /// Read a pre-adoption v2 Claim guard for Phase R rollback (supports both
    /// plain and journaled allocation markers) together with provider send finality.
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
                doc! {
                    V2_CLAIM_GUARD: { "$type": "object" },
                    DETACHED_AUTHORITY: { "$exists": false },
                },
                doc! { "$expr": { "$in": ["$op_create_allocation_dispatch", { "$literal": &forms }] } },
            ] })
            .projection(doc! {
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
        let raw_guard = row
            .get_document(V2_CLAIM_GUARD)
            .map_err(|_| SandboxStoreError::Corrupt("invalid v2 claim guard".into()))?;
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
        let journaled = row.get_document("op_create_allocation_dispatch").ok() == Some(&forms[1]);
        let post_finality = match row
            .get_document("op_create_provider_posts")
            .ok()
            .and_then(|posts| posts.get_document("claim").ok())
        {
            None if journaled => V2ClaimPostFinality::Unsent,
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
                    V2ClaimPostFinality::Ambiguous => {
                        evidence_id
                            .strip_prefix(&exact_uid_prefix)
                            .is_some_and(|uid| !uid.is_empty())
                    }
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
