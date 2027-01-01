//! Durable Warm Pool v2 store. Multi-document mutations use guarded snapshot transactions.

pub(crate) mod adapter_contract;
mod admin_ledger;
mod admin_selection;
mod admin_txns;
mod claim_txns;
pub(crate) mod detached_home;
pub(crate) mod documents;
pub(crate) mod layer3_bridge;
mod lease_ops;
mod mutation_permit_store;
pub(crate) mod prepared_buffer;
mod prepared_predecessor;
mod prepared_surplus;
mod reconcile_txns;
mod release_queries;
mod release_txns;
mod release_txns_fast;
pub(crate) mod selection;
mod snapshot_tx;
pub(crate) mod types;

use cma_am_mongo_primitives::guarded::TransitionOutcome;
use cma_service_migrations::warm_pool_v2::{LANE_RELEASES, WARM_POOL_TARGETS_V2};
use layer2_core::warm_pool::{PoolOpKind, WarmPoolLane, WarmPoolStatus};
use mongodb::{bson::Document, Client, Collection, Database};

use crate::{
    sandbox::worker::fenced_timeout::OperationContext,
    store::{
        durability::majority_collection,
        operation::OPERATIONS,
        outbox_debts::{GuardOutcome, OutboxDebtStore, PoolClaimDiagnostic},
        sandbox_mongo::MongoSandboxStore,
    },
};

pub(crate) use cma_pools::WritablePoolShape;
pub(crate) use documents::{LaneReleaseDoc, WarmPoolTargetDoc};
pub(crate) use types::{
    AdminAdmitOutcome, AdminOpSettlementKey, AdminPoolWriteKind, AdminPoolWriteRequest,
    ClaimGuardReceipt, EnsureColdTargetInput, LanePromotionOutcome, LaneStageOutcome,
    Op1BClaimGuardInput, OpLeaseTakeoverOutcome, PoolStatusTransitionInput,
    PreparedRefillGuardInput, PromoteLaneCandidateInput, ReconcileObservation,
    StageLaneCandidateInput, WarmPoolV2StoreError,
};

/// MongoDB-backed implementation of `WarmPoolV2Store`.
#[derive(Clone)]
pub(crate) struct MongoWarmPoolV2Store {
    client: Client,
    lane_releases: Collection<Document>,
    targets: Collection<Document>,
    sandboxes: Collection<Document>,
    outbox: OutboxDebtStore,
    pools: cma_pools::PoolsStore,
    operation_claims: Collection<Document>,
    deployment_id: String,
    refill_creator: Option<String>,
}

impl MongoWarmPoolV2Store {
    #[cfg(test)]
    pub(crate) fn new(database: &Database, deployment_id: impl Into<String>) -> Self {
        Self::with_outbox(database, deployment_id, OutboxDebtStore::new(database))
    }

    fn with_outbox(
        database: &Database,
        deployment_id: impl Into<String>,
        outbox: OutboxDebtStore,
    ) -> Self {
        Self {
            client: database.client().clone(),
            lane_releases: majority_collection(database, LANE_RELEASES),
            targets: majority_collection(database, WARM_POOL_TARGETS_V2),
            sandboxes: majority_collection(database, "sandboxes"),
            outbox,
            pools: cma_pools::PoolsStore::new(database.clone()),
            operation_claims: majority_collection(database, OPERATIONS),
            deployment_id: deployment_id.into(),
            refill_creator: None,
        }
    }

    pub(crate) fn for_sandbox_store(
        store: &MongoSandboxStore,
        deployment_id: impl Into<String>,
    ) -> Self {
        let database = store.client.database(&store.sandboxes.namespace().db);
        Self::with_outbox(&database, deployment_id, store.outbox_debts())
    }
}

/// Durable Warm Pool v2 storage trait.
#[async_trait::async_trait]
pub(crate) trait WarmPoolV2Store: Send + Sync {
    async fn pending_claim_diagnostics(
        &self,
        pool_id: &str,
    ) -> Result<Vec<PoolClaimDiagnostic>, WarmPoolV2StoreError>;
    async fn bootstrap_seed_lane_releases(
        &self,
        agent_image: Option<&str>,
        machine_image: Option<&str>,
        now_ms: i64,
    ) -> Result<Vec<LaneReleaseDoc>, WarmPoolV2StoreError>;
    async fn tx_select_pool_and_guard_claim(
        &self,
        input: &Op1BClaimGuardInput,
    ) -> Result<ClaimGuardReceipt, WarmPoolV2StoreError>;
    async fn tx_select_pool_for_prepared_refill(
        &self,
        input: &PreparedRefillGuardInput,
    ) -> Result<ClaimGuardReceipt, WarmPoolV2StoreError>;

    async fn tx_commit_adoption_and_detach(
        &self,
        claim_key: &str,
        debt_key: &str,
        sandbox_ctx: &OperationContext,
        authority: &adapter_contract::DetachedHomeAuthority,
        now_ms: i64,
    ) -> Result<Option<String>, WarmPoolV2StoreError>;

    async fn tx_commit_adoption_and_detach_with_wake(
        &self,
        claim_key: &str,
        debt_key: &str,
        sandbox_ctx: &OperationContext,
        authority: &adapter_contract::DetachedHomeAuthority,
        now_ms: i64,
    ) -> Result<(Option<String>, bool), WarmPoolV2StoreError> {
        let decremented = self
            .tx_commit_adoption_and_detach(claim_key, debt_key, sandbox_ctx, authority, now_ms)
            .await?;
        let wake = decremented.is_some();
        Ok((decremented, wake))
    }

    #[cfg(test)]
    async fn tx_commit_prepared_adoption(
        &self,
        claim_key: &str,
        debt_key: &str,
        now_ms: i64,
    ) -> Result<Option<String>, WarmPoolV2StoreError>;

    async fn tx_activate_pool_claim_cleanup_on_abort(
        &self,
        debt_key: &str,
        last_known_sandbox_name: Option<&str>,
        now_ms: i64,
    ) -> Result<GuardOutcome, WarmPoolV2StoreError>;

    async fn tx_stage_lane_candidate(
        &self,
        input: &StageLaneCandidateInput,
    ) -> Result<LaneStageOutcome, WarmPoolV2StoreError>;

    async fn tx_promote_lane_candidate(
        &self,
        input: &PromoteLaneCandidateInput,
    ) -> Result<LanePromotionOutcome, WarmPoolV2StoreError>;

    async fn tx_promote_lane_candidate_with_hint(
        &self,
        input: &PromoteLaneCandidateInput,
        _hint: Option<&LaneReleaseDoc>,
    ) -> Result<LanePromotionOutcome, WarmPoolV2StoreError> {
        self.tx_promote_lane_candidate(input).await
    }

    #[cfg(test)]
    async fn tx_abort_expired_candidate(
        &self,
        lane: WarmPoolLane,
        expected_lane_fence: u64,
        candidate_pool_id: &str,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2StoreError>;

    async fn tx_abort_lane_candidate(
        &self,
        lane: WarmPoolLane,
        expected_release_seq: u64,
        candidate_pool_id: &str,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2StoreError>;

    async fn tx_retarget_lane_default(
        &self,
        lane: WarmPoolLane,
        pool_id: &str,
        target_replicas: u32,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2StoreError>;

    async fn tx_ensure_on_demand_cold_target(
        &self,
        input: &EnsureColdTargetInput,
    ) -> Result<WarmPoolTargetDoc, WarmPoolV2StoreError>;

    async fn tx_transition_pool_status(
        &self,
        input: &PoolStatusTransitionInput,
    ) -> Result<TransitionOutcome, WarmPoolV2StoreError>;

    async fn tx_record_reconcile_observation(
        &self,
        pool_id: &str,
        expected_fence: u64,
        expected_status: WarmPoolStatus,
        observation: &ReconcileObservation,
    ) -> Result<TransitionOutcome, WarmPoolV2StoreError>;

    async fn tx_reacquire_or_takeover_pool_op(
        &self,
        pool_id: &str,
        op_id: &str,
        op_kind: PoolOpKind,
        owner_member: &str,
        now_ms: i64,
    ) -> Result<OpLeaseTakeoverOutcome, WarmPoolV2StoreError>;

    async fn tx_admin_admit_pool_op(
        &self,
        req: &AdminPoolWriteRequest,
        ready: &crate::store::warm_pools_v2::types::PoolReadyCount<'_>,
    ) -> Result<AdminAdmitOutcome, WarmPoolV2StoreError>;

    async fn list_owned_non_retired_targets(
        &self,
        shards: &[u16],
    ) -> Result<Vec<WarmPoolTargetDoc>, WarmPoolV2StoreError>;

    async fn list_owned_lane_releases(
        &self,
        shards: &[u16],
    ) -> Result<Vec<LaneReleaseDoc>, WarmPoolV2StoreError>;

    async fn get_lane_release(
        &self,
        lane: WarmPoolLane,
    ) -> Result<Option<LaneReleaseDoc>, WarmPoolV2StoreError>;

    async fn get_target(
        &self,
        pool_id: &str,
    ) -> Result<Option<WarmPoolTargetDoc>, WarmPoolV2StoreError>;

    async fn admin_inventory(
        &self,
    ) -> Result<(Vec<WarmPoolTargetDoc>, Vec<LaneReleaseDoc>), WarmPoolV2StoreError>;

    async fn resolve_writable_pool_for_shape(
        &self,
        _lane: WarmPoolLane,
        _plan: &layer3_adapter::agent_sandbox::NativePoolConfiguration,
    ) -> Result<WritablePoolShape, WarmPoolV2StoreError> {
        Ok(WritablePoolShape::Absent { next_generation: 0 })
    }
}

#[async_trait::async_trait]
impl WarmPoolV2Store for MongoWarmPoolV2Store {
    // formal: blocked — Forward the exact pool and ordered diagnostic rows through the async storage boundary. | OutboxDebtStore, MongoDB and async_trait | Pending and Ready are future states. The Outbox result is preserved on success and errors are wrapped through WarmPoolV2StoreError::Outbox. | warm_pools_v2::tests::selectable_pool_tests::pool_claim_diagnostics_preserve_rows_and_forward_the_same_error
    async fn pending_claim_diagnostics(
        &self,
        pool_id: &str,
    ) -> Result<Vec<PoolClaimDiagnostic>, WarmPoolV2StoreError> {
        Ok(self.outbox.pending_claim_diagnostics(pool_id).await?)
    }

    async fn bootstrap_seed_lane_releases(
        &self,
        agent_image: Option<&str>,
        machine_image: Option<&str>,
        now_ms: i64,
    ) -> Result<Vec<LaneReleaseDoc>, WarmPoolV2StoreError> {
        self.bootstrap_seed_lane_releases_impl(agent_image, machine_image, now_ms)
            .await
    }

    async fn tx_select_pool_and_guard_claim(
        &self,
        input: &Op1BClaimGuardInput,
    ) -> Result<ClaimGuardReceipt, WarmPoolV2StoreError> {
        self.tx_select_pool_and_guard_claim_impl(input).await
    }

    async fn tx_select_pool_for_prepared_refill(
        &self,
        input: &PreparedRefillGuardInput,
    ) -> Result<ClaimGuardReceipt, WarmPoolV2StoreError> {
        self.tx_select_pool_for_prepared_refill_impl(input).await
    }

    async fn tx_commit_adoption_and_detach(
        &self,
        claim_key: &str,
        debt_key: &str,
        sandbox_ctx: &OperationContext,
        authority: &adapter_contract::DetachedHomeAuthority,
        now_ms: i64,
    ) -> Result<Option<String>, WarmPoolV2StoreError> {
        self.tx_commit_adoption_and_detach_impl(claim_key, debt_key, sandbox_ctx, authority, now_ms)
            .await
    }

    async fn tx_commit_adoption_and_detach_with_wake(
        &self,
        claim_key: &str,
        debt_key: &str,
        sandbox_ctx: &OperationContext,
        authority: &adapter_contract::DetachedHomeAuthority,
        now_ms: i64,
    ) -> Result<(Option<String>, bool), WarmPoolV2StoreError> {
        self.tx_commit_adoption_and_detach_with_wake_impl(
            claim_key,
            debt_key,
            sandbox_ctx,
            authority,
            now_ms,
        )
        .await
    }

    #[cfg(test)]
    async fn tx_commit_prepared_adoption(
        &self,
        claim_key: &str,
        debt_key: &str,
        now_ms: i64,
    ) -> Result<Option<String>, WarmPoolV2StoreError> {
        self.tx_commit_prepared_adoption_impl(claim_key, debt_key, now_ms)
            .await
    }

    async fn tx_activate_pool_claim_cleanup_on_abort(
        &self,
        debt_key: &str,
        last_known_sandbox_name: Option<&str>,
        now_ms: i64,
    ) -> Result<GuardOutcome, WarmPoolV2StoreError> {
        self.tx_activate_pool_claim_cleanup_on_abort_impl(debt_key, last_known_sandbox_name, now_ms)
            .await
    }

    async fn tx_stage_lane_candidate(
        &self,
        input: &StageLaneCandidateInput,
    ) -> Result<LaneStageOutcome, WarmPoolV2StoreError> {
        self.tx_stage_lane_candidate_impl(input).await
    }

    async fn tx_promote_lane_candidate(
        &self,
        input: &PromoteLaneCandidateInput,
    ) -> Result<LanePromotionOutcome, WarmPoolV2StoreError> {
        self.tx_promote_lane_candidate_impl(input).await
    }
    async fn tx_promote_lane_candidate_with_hint(
        &self,
        input: &PromoteLaneCandidateInput,
        hint: Option<&LaneReleaseDoc>,
    ) -> Result<LanePromotionOutcome, WarmPoolV2StoreError> {
        self.tx_promote_lane_candidate_with_hint_impl(input, hint)
            .await
    }

    #[cfg(test)]
    async fn tx_abort_expired_candidate(
        &self,
        lane: WarmPoolLane,
        expected_lane_fence: u64,
        candidate_pool_id: &str,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2StoreError> {
        self.tx_abort_expired_candidate_impl(lane, expected_lane_fence, candidate_pool_id, now_ms)
            .await
    }

    async fn tx_abort_lane_candidate(
        &self,
        lane: WarmPoolLane,
        expected_release_seq: u64,
        candidate_pool_id: &str,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2StoreError> {
        self.tx_abort_lane_candidate_impl(lane, expected_release_seq, candidate_pool_id, now_ms)
            .await
    }

    async fn tx_retarget_lane_default(
        &self,
        lane: WarmPoolLane,
        pool_id: &str,
        target_replicas: u32,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2StoreError> {
        self.tx_retarget_lane_default_impl(lane, pool_id, target_replicas, now_ms)
            .await
    }

    async fn tx_ensure_on_demand_cold_target(
        &self,
        input: &EnsureColdTargetInput,
    ) -> Result<WarmPoolTargetDoc, WarmPoolV2StoreError> {
        self.tx_ensure_on_demand_cold_target_impl(input).await
    }

    async fn tx_transition_pool_status(
        &self,
        input: &PoolStatusTransitionInput,
    ) -> Result<TransitionOutcome, WarmPoolV2StoreError> {
        self.tx_transition_pool_status_impl(input).await
    }

    async fn tx_record_reconcile_observation(
        &self,
        pool_id: &str,
        expected_fence: u64,
        expected_status: WarmPoolStatus,
        observation: &ReconcileObservation,
    ) -> Result<TransitionOutcome, WarmPoolV2StoreError> {
        self.tx_record_reconcile_observation_impl(
            pool_id,
            expected_fence,
            expected_status,
            observation,
        )
        .await
    }

    async fn tx_reacquire_or_takeover_pool_op(
        &self,
        pool_id: &str,
        op_id: &str,
        op_kind: PoolOpKind,
        owner_member: &str,
        now_ms: i64,
    ) -> Result<OpLeaseTakeoverOutcome, WarmPoolV2StoreError> {
        self.tx_reacquire_or_takeover_pool_op_impl(pool_id, op_id, op_kind, owner_member, now_ms)
            .await
    }

    async fn tx_admin_admit_pool_op(
        &self,
        req: &AdminPoolWriteRequest,
        ready: &crate::store::warm_pools_v2::types::PoolReadyCount<'_>,
    ) -> Result<AdminAdmitOutcome, WarmPoolV2StoreError> {
        self.tx_admin_admit_pool_op_impl(req, ready).await
    }

    async fn list_owned_non_retired_targets(
        &self,
        shards: &[u16],
    ) -> Result<Vec<WarmPoolTargetDoc>, WarmPoolV2StoreError> {
        self.list_owned_non_retired_targets_impl(shards).await
    }

    async fn list_owned_lane_releases(
        &self,
        shards: &[u16],
    ) -> Result<Vec<LaneReleaseDoc>, WarmPoolV2StoreError> {
        self.list_owned_lane_releases_impl(shards).await
    }

    async fn get_lane_release(
        &self,
        lane: WarmPoolLane,
    ) -> Result<Option<LaneReleaseDoc>, WarmPoolV2StoreError> {
        self.get_lane_release_impl(lane).await
    }

    async fn get_target(
        &self,
        pool_id: &str,
    ) -> Result<Option<WarmPoolTargetDoc>, WarmPoolV2StoreError> {
        self.get_target_impl(pool_id).await
    }

    async fn admin_inventory(
        &self,
    ) -> Result<(Vec<WarmPoolTargetDoc>, Vec<LaneReleaseDoc>), WarmPoolV2StoreError> {
        self.admin_inventory_impl().await
    }

    async fn resolve_writable_pool_for_shape(
        &self,
        lane: WarmPoolLane,
        plan: &layer3_adapter::agent_sandbox::NativePoolConfiguration,
    ) -> Result<WritablePoolShape, WarmPoolV2StoreError> {
        self.resolve_writable_pool_for_shape_impl(lane, plan).await
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::{
    insert_provisioning_sandbox, migrate_test_db, synthetic_op_ctx, synthetic_pool_target,
};

#[cfg(feature = "qualification-hooks")]
impl MongoWarmPoolV2Store {
    /// The original target BSON for the qualification receipt.
    pub(crate) async fn target_document_bytes(
        &self,
        pool_id: &str,
    ) -> Result<Option<Vec<u8>>, WarmPoolV2StoreError> {
        use mongodb::bson::{doc, RawDocumentBuf};

        let targets = self.targets.clone_with_type::<RawDocumentBuf>();
        cma_pools::qualification_read::target_document_bytes(
            pool_id,
            |id| async move {
                targets
                    .find_one(doc! { "_id": id })
                    .await
                    .map_err(WarmPoolV2StoreError::from)
            },
            RawDocumentBuf::into_bytes,
        )
        .await
    }
}
