//! Durable MongoDB store for Warm Pool v2 (`lane_releases`, `warm_pool_targets_v2`, `pool_claim_leases`).
//!
//! All multi-document mutations execute inside guarded MongoDB snapshot transactions
//! (`start_transaction` / `commit_transaction` / `GuardedTerminal::abort_guarded`),
//! reusing `cma-am-mongo-primitives::guarded` fences and `operation_claims` for
//! 3-state admin idempotency.

pub(crate) mod adapter_contract;
mod admin_ledger;
mod admin_txns;
mod claim_txns;
pub(crate) mod documents;
pub(crate) mod layer3_bridge;
mod lease_ops;
pub(crate) mod prepared_buffer;
#[cfg(feature = "qualification-hooks")]
mod qualification;
mod reconcile_txns;
mod release_queries;
mod release_txns;
pub(crate) mod types;

use std::{future::Future, pin::Pin};

use cma_am_mongo_primitives::guarded::TransitionOutcome;
use cma_service_migrations::warm_pool_v2::{
    LANE_RELEASES, POOL_CLAIM_LEASES, WARM_POOL_TARGETS_V2,
};
use layer2_core::warm_pool::{PoolOpKind, WarmPoolLane, WarmPoolStatus};
use mongodb::{bson::Document, Client, ClientSession, Collection, Database};

use crate::{
    sandbox::worker::fenced_timeout::OperationContext,
    store::{
        durability::majority_collection,
        operation::OPERATIONS,
        outbox_debts::{GuardOutcome, OutboxDebtStore},
        sandbox_mongo::{
            commit_transaction, is_transient, start_transaction, transient_retry_delay,
            CommitOutcome, MongoSandboxStore, TRANSACTION_ATTEMPTS,
        },
        transaction_terminal::GuardedTerminal as _,
    },
    telemetry::evidence::{Stamp, TxnWindow},
};

pub(crate) use documents::{LaneReleaseDoc, WarmPoolTargetDoc};
use types::AdminOpSettlementKey;
pub(crate) use types::{
    AdminAdmitOutcome, AdminPoolWriteKind, AdminPoolWriteRequest, ClaimGuardReceipt,
    EnsureColdTargetInput, LanePromotionOutcome, LaneStageOutcome, Op1BClaimGuardInput,
    OpLeaseTakeoverOutcome, PoolStatusTransitionInput, PreparedRefillGuardInput,
    PromoteLaneCandidateInput, ReconcileObservation, StageLaneCandidateInput, WarmPoolV2StoreError,
};

/// MongoDB-backed implementation of `WarmPoolV2Store`.
#[derive(Clone)]
pub(crate) struct MongoWarmPoolV2Store {
    client: Client,
    lane_releases: Collection<Document>,
    targets: Collection<Document>,
    claim_leases: Collection<Document>,
    sandboxes: Collection<Document>,
    outbox: OutboxDebtStore,
    operation_claims: Collection<Document>,
    deployment_id: String,
}

impl MongoWarmPoolV2Store {
    pub(crate) fn new(database: &Database, deployment_id: impl Into<String>) -> Self {
        Self {
            client: database.client().clone(),
            lane_releases: majority_collection(database, LANE_RELEASES),
            targets: majority_collection(database, WARM_POOL_TARGETS_V2),
            claim_leases: majority_collection(database, POOL_CLAIM_LEASES),
            sandboxes: majority_collection(database, "sandboxes"),
            outbox: OutboxDebtStore::new(database),
            operation_claims: majority_collection(database, OPERATIONS),
            deployment_id: deployment_id.into(),
        }
    }

    pub(crate) fn for_sandbox_store(
        store: &MongoSandboxStore,
        deployment_id: impl Into<String>,
    ) -> Self {
        let database = store.client.database(&store.sandboxes.namespace().db);
        Self::new(&database, deployment_id)
    }

    #[cfg(test)]
    pub(crate) fn outbox(&self) -> &OutboxDebtStore {
        &self.outbox
    }

    /// Run `body` in a snapshot transaction, retrying transient failures.
    /// The second argument only bounds every session borrow `'a` by
    /// `'env`, so the body's future may borrow `self` and the caller's
    /// locals for the whole transaction.
    pub(super) async fn run_snapshot_tx<'env, T, F>(
        &'env self,
        body: F,
    ) -> Result<T, WarmPoolV2StoreError>
    where
        F: for<'a> FnMut(
            &'a mut ClientSession,
            &'a &'env (),
        ) -> Pin<
            Box<dyn Future<Output = Result<T, WarmPoolV2StoreError>> + Send + 'a>,
        >,
    {
        Ok(self.run_snapshot_tx_window(body).await?.0)
    }

    /// [`Self::run_snapshot_tx`], also returning the winning attempt's window.
    pub(super) async fn run_snapshot_tx_window<'env, T, F>(
        &'env self,
        mut body: F,
    ) -> Result<(T, TxnWindow), WarmPoolV2StoreError>
    where
        F: for<'a> FnMut(
            &'a mut ClientSession,
            &'a &'env (),
        ) -> Pin<
            Box<dyn Future<Output = Result<T, WarmPoolV2StoreError>> + Send + 'a>,
        >,
    {
        for attempt in 1..=TRANSACTION_ATTEMPTS {
            let mut session = self.client.start_session().await?;
            start_transaction(&mut session).await?;
            let started = Stamp::now();
            match body(&mut session, &&()).await {
                Ok(value) => match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => {
                        let committed = Stamp::now();
                        return Ok((value, TxnWindow { started, committed }));
                    }
                    CommitOutcome::Retry(error) if attempt < TRANSACTION_ATTEMPTS => {
                        let _ = session.abort_guarded().await;
                        tokio::time::sleep(transient_retry_delay(attempt)).await;
                        tracing::debug!(attempt, %error, "retrying warm_pool_v2 transaction commit");
                    }
                    CommitOutcome::Retry(error)
                    | CommitOutcome::Unknown(error)
                    | CommitOutcome::Failed(error) => {
                        return Err(WarmPoolV2StoreError::Mongo(error));
                    }
                },
                Err(WarmPoolV2StoreError::Mongo(error))
                    if is_transient(&error) && attempt < TRANSACTION_ATTEMPTS =>
                {
                    let _ = session.abort_guarded().await;
                    tokio::time::sleep(transient_retry_delay(attempt)).await;
                    tracing::debug!(attempt, %error, "retrying transient warm_pool_v2 transaction");
                }
                Err(error) => {
                    let _ = session.abort_guarded().await;
                    return Err(error);
                }
            }
        }
        Err(WarmPoolV2StoreError::Unavailable(
            "warm_pool_v2 transaction exhausted retries".into(),
        ))
    }
}

/// Durable Warm Pool v2 store contract consumed by WP-2 (`provision_pool_v2`, `worker_v2`)
/// and WP-3 (reconcilers, admin API, runtime pointer adapter).
#[async_trait::async_trait]
pub(crate) trait WarmPoolV2Store: Send + Sync {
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

    async fn list_targets_for_admin(
        &self,
        lane: Option<WarmPoolLane>,
        include_retired: bool,
    ) -> Result<Vec<WarmPoolTargetDoc>, WarmPoolV2StoreError>;
}

#[async_trait::async_trait]
impl WarmPoolV2Store for MongoWarmPoolV2Store {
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
    ) -> Result<AdminAdmitOutcome, WarmPoolV2StoreError> {
        self.tx_admin_admit_pool_op_impl(req).await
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

    async fn list_targets_for_admin(
        &self,
        lane: Option<WarmPoolLane>,
        include_retired: bool,
    ) -> Result<Vec<WarmPoolTargetDoc>, WarmPoolV2StoreError> {
        self.list_targets_for_admin_impl(lane, include_retired)
            .await
    }
}

#[cfg(test)]
mod tests;
