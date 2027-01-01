//! Adapts `WarmPoolV2Store` to the pool controllers' `PoolStore` port.

use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

use async_trait::async_trait;
use cma_am_mongo_primitives::guarded::TransitionOutcome;
use cma_pools::mutation_permit_bridge::{self, MutationPermitStore};
use layer2_core::warm_pool::{
    LaneRelease, PermitAdmission, PoolMutationPermit, PoolOpKind, PoolOpLease, WarmPoolLane,
};
use layer3_adapter::agent_sandbox::NativePoolBinding;

use super::admin_service::CONFIGURE_ROUTE;
use super::commit_events;
use super::metrics::timed_txn;
use super::ports::{
    AdminAdmission, AdminPoolWrite, CandidateStage, ColdTargetRequest, LanePromotion,
    MutationRequest, PoolPlanner, PoolStore, PoolTargetRecord, PoolTransition, WarmPoolV2Error,
};
use crate::store::outbox_debts::PoolClaimDiagnostic;
use crate::store::warm_pools_v2::{
    AdminAdmitOutcome, AdminPoolWriteRequest, EnsureColdTargetInput, OpLeaseTakeoverOutcome,
    PoolStatusTransitionInput, PromoteLaneCandidateInput, ReconcileObservation,
    StageLaneCandidateInput, WarmPoolV2Store, WarmPoolV2StoreError,
};

mod projection;

/// Implements the controller's `PoolStore` port using `WarmPoolV2Store`.
pub(crate) struct WarmPoolV2StoreBridge {
    store: Arc<dyn WarmPoolV2Store>,
    permits: Arc<dyn MutationPermitStore<Error = WarmPoolV2StoreError>>,
    planner: Arc<dyn PoolPlanner>,
    next_op: AtomicU64,
}

impl WarmPoolV2StoreBridge {
    pub(crate) fn new(
        store: Arc<dyn WarmPoolV2Store>,
        permits: Arc<dyn MutationPermitStore<Error = WarmPoolV2StoreError>>,
        planner: Arc<dyn PoolPlanner>,
    ) -> Self {
        Self {
            store,
            permits,
            planner,
            next_op: AtomicU64::new(0),
        }
    }

    fn next_op_id(&self, prefix: &str) -> String {
        let seq = self.next_op.fetch_add(1, Ordering::Relaxed) + 1;
        format!("{prefix}:{seq}")
    }
}

fn map_store_err(error: WarmPoolV2StoreError) -> WarmPoolV2Error {
    WarmPoolV2Error::Store(error.to_string())
}

#[async_trait]
impl PoolStore for WarmPoolV2StoreBridge {
    // formal: blocked — Forward the exact diagnostic read and its original error text. | WarmPoolV2Store trait future and WarmPoolV2StoreError | Await the supplied storage port and carry its result through map_store_err. | warm_pools_v2::tests::selectable_pool_tests::pool_claim_diagnostics_preserve_rows_and_forward_the_same_error
    async fn pending_claim_diagnostics(
        &self,
        pool_id: &str,
    ) -> Result<Vec<PoolClaimDiagnostic>, WarmPoolV2Error> {
        self.store
            .pending_claim_diagnostics(pool_id)
            .await
            .map_err(map_store_err)
    }

    async fn seed_lane_releases(&self, now_ms: i64) -> Result<(), WarmPoolV2Error> {
        self.store
            .bootstrap_seed_lane_releases(None, None, now_ms)
            .await
            .map(|_| ())
            .map_err(map_store_err)
    }

    async fn lane_releases(&self, shards: &[u16]) -> Result<Vec<LaneRelease>, WarmPoolV2Error> {
        let docs = self
            .store
            .list_owned_lane_releases(shards)
            .await
            .map_err(map_store_err)?;
        Ok(docs.into_iter().map(|doc| doc.release).collect())
    }

    async fn stage_lane_candidate(
        &self,
        stage: &CandidateStage<'_>,
    ) -> Result<bool, WarmPoolV2Error> {
        let input = StageLaneCandidateInput {
            lane: stage.lane,
            expected_release_seq: Some(stage.expected_release_seq),
            pool_id: stage.candidate.pool_id.clone(),
            target_image: stage.candidate.target_image.clone(),
            isolation_profile_sha256: stage.isolation_profile_sha256.to_owned(),
            target_replicas: stage.target_replicas,
            configuration: Some(stage.configuration.clone()),
            op_id: self.next_op_id("stage"),
            owner_member: stage.owner_member.to_owned(),
            now_ms: stage.now_ms,
        };
        match timed_txn(
            "stage_candidate",
            self.store.tx_stage_lane_candidate(&input),
        )
        .await
        {
            Ok(outcome) => {
                tracing::debug!(lane = %outcome.lane.release.lane, pool_id = %outcome.candidate_target.target.pool_id, preempted = ?outcome.preempted_pool_id, "warm pool v2 lane candidate staged");
                Ok(true)
            }
            Err(
                WarmPoolV2StoreError::Conflict("lane_release_seq_moved")
                | WarmPoolV2StoreError::Conflict("target_mode_collision")
                | WarmPoolV2StoreError::NotWritable { .. }
                | WarmPoolV2StoreError::StaleFence
                | WarmPoolV2StoreError::Superseded,
            ) => Ok(false),
            Err(error) => Err(map_store_err(error)),
        }
    }

    async fn promote_lane_candidate(
        &self,
        lane: WarmPoolLane,
        expected_release_seq: u64,
        candidate_pool_id: &str,
        expected_op_fence: u64,
        owner_member: &str,
        cooldown_ms: i64,
        now_ms: i64,
    ) -> Result<LanePromotion, WarmPoolV2Error> {
        let Some(lane_doc) = self
            .store
            .get_lane_release(lane)
            .await
            .map_err(map_store_err)?
        else {
            return Ok(LanePromotion::Stale);
        };
        if lane_doc.release.release_seq != expected_release_seq {
            return Ok(LanePromotion::Stale);
        }
        let Some(candidate) = lane_doc
            .release
            .candidate
            .as_ref()
            .filter(|candidate| candidate.pool_id == candidate_pool_id)
        else {
            return Ok(LanePromotion::Stale);
        };
        let input = PromoteLaneCandidateInput {
            lane,
            expected_lane_fence: (expected_op_fence != 0).then_some(expected_op_fence),
            candidate_pool_id: candidate_pool_id.to_owned(),
            candidate_release_seq: candidate.release_seq,
            owner_member: owner_member.to_owned(),
            cooldown_ms,
            now_ms,
        };
        match timed_txn(
            "promote",
            self.store
                .tx_promote_lane_candidate_with_hint(&input, Some(&lane_doc)),
        )
        .await
        {
            Ok(outcome) => {
                commit_events::promotion_committed(&outcome);
                let superseded_pool_id = outcome
                    .superseded_pool_id
                    .filter(|old| old != candidate_pool_id);
                Ok(LanePromotion::Promoted { superseded_pool_id })
            }
            Err(
                WarmPoolV2StoreError::StaleFence
                | WarmPoolV2StoreError::Superseded
                | WarmPoolV2StoreError::Promotion(_)
                | WarmPoolV2StoreError::Conflict(_),
            ) => Ok(LanePromotion::Stale),
            Err(error) => Err(map_store_err(error)),
        }
    }

    async fn abort_lane_candidate(
        &self,
        lane: WarmPoolLane,
        expected_release_seq: u64,
        candidate_pool_id: &str,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2Error> {
        let abort = self.store.tx_abort_lane_candidate(
            lane,
            expected_release_seq,
            candidate_pool_id,
            now_ms,
        );
        timed_txn("abort_candidate", abort)
            .await
            .map_err(map_store_err)
    }

    async fn retarget_lane_default(
        &self,
        lane: WarmPoolLane,
        pool_id: &str,
        target_replicas: u32,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2Error> {
        let retarget = self
            .store
            .tx_retarget_lane_default(lane, pool_id, target_replicas, now_ms);
        timed_txn("retarget_default", retarget)
            .await
            .map_err(map_store_err)
    }

    async fn pool_targets(&self, shards: &[u16]) -> Result<Vec<PoolTargetRecord>, WarmPoolV2Error> {
        let docs = self
            .store
            .list_owned_non_retired_targets(shards)
            .await
            .map_err(map_store_err)?;
        docs.into_iter()
            .map(|doc| self.project_target(doc))
            .collect()
    }

    async fn pool_target(
        &self,
        pool_id: &str,
    ) -> Result<Option<PoolTargetRecord>, WarmPoolV2Error> {
        self.store
            .get_target(pool_id)
            .await
            .map_err(map_store_err)?
            .map(|doc| self.project_target(doc))
            .transpose()
    }

    async fn admin_inventory(
        &self,
    ) -> Result<(Vec<PoolTargetRecord>, Vec<LaneRelease>), WarmPoolV2Error> {
        let (targets, lanes) = self.store.admin_inventory().await.map_err(map_store_err)?;
        let targets = targets
            .into_iter()
            .map(|doc| self.project_target(doc))
            .collect::<Result<_, _>>()?;
        Ok((targets, lanes.into_iter().map(|doc| doc.release).collect()))
    }

    async fn ensure_cold_target(
        &self,
        request: &ColdTargetRequest<'_>,
    ) -> Result<PoolTargetRecord, WarmPoolV2Error> {
        let input = EnsureColdTargetInput {
            pool_id: request.pool_id.to_owned(),
            lane: request.lane,
            image: request.configuration.spec.image.uri.clone(),
            isolation_profile_sha256: request.isolation_profile_sha256.to_owned(),
            configuration: Some(request.configuration.clone()),
            idle_ttl_ms: Some(request.idle_ttl_ms),
            op_id: self.next_op_id("cold"),
            owner_member: request.owner_member.to_owned(),
            now_ms: request.now_ms,
        };
        let ensure = self.store.tx_ensure_on_demand_cold_target(&input);
        let doc = timed_txn("ensure_cold", ensure)
            .await
            .map_err(map_store_err)?;
        self.project_target(doc)
    }

    async fn take_pool_op(
        &self,
        pool_id: &str,
        op_kind: PoolOpKind,
        owner_member: &str,
        now_ms: i64,
    ) -> Result<Option<PoolTargetRecord>, WarmPoolV2Error> {
        let Some(current) = self
            .store
            .get_target(pool_id)
            .await
            .map_err(map_store_err)?
        else {
            return Ok(None);
        };
        // Preserve incumbent or pending admin op_id across acquisition, renewal, or
        // takeover so any pending operation_claims entry settles on convergence.
        let op_id = current
            .target
            .op_lease
            .as_ref()
            .map(|lease| lease.op_id.clone())
            .or_else(|| {
                current
                    .pending_admin_settlement
                    .as_ref()
                    .map(|pending| pending.op_id.clone())
            })
            .unwrap_or_else(|| self.next_op_id("pool-op"));
        let take = self.store.tx_reacquire_or_takeover_pool_op(
            pool_id,
            &op_id,
            op_kind,
            owner_member,
            now_ms,
        );
        match timed_txn("take_pool_op", take)
            .await
            .map_err(map_store_err)?
        {
            OpLeaseTakeoverOutcome::Acquired { lease } => {
                let mut refreshed = self
                    .store
                    .get_target(pool_id)
                    .await
                    .map_err(map_store_err)?
                    .unwrap_or(current);
                refreshed.target.op_lease = Some(lease);
                self.project_target(refreshed).map(Some)
            }
            OpLeaseTakeoverOutcome::NotDue | OpLeaseTakeoverOutcome::StaleOrTerminal => Ok(None),
        }
    }

    async fn admit_mutation(
        &self,
        request: &MutationRequest<'_>,
    ) -> Result<PermitAdmission, WarmPoolV2Error> {
        mutation_permit_bridge::admit_permit(self.permits.as_ref(), request)
            .await
            .map_err(map_store_err)
    }

    async fn settle_mutation(
        &self,
        pool_id: &str,
        permit_id: &str,
    ) -> Result<bool, WarmPoolV2Error> {
        mutation_permit_bridge::settle_permit(self.permits.as_ref(), pool_id, permit_id)
            .await
            .map_err(map_store_err)
    }

    async fn mutation_permit(
        &self,
        pool_id: &str,
    ) -> Result<Option<PoolMutationPermit>, WarmPoolV2Error> {
        mutation_permit_bridge::recorded_permit(self.permits.as_ref(), pool_id)
            .await
            .map_err(map_store_err)
    }

    async fn transition_pool(&self, edge: &PoolTransition<'_>) -> Result<bool, WarmPoolV2Error> {
        let input = PoolStatusTransitionInput {
            expected_selected: edge.expected_selected,
            pool_id: edge.pool_id.to_owned(),
            expected_revision: edge.expected_revision,
            expected_fence: edge.expected_op_fence,
            from: edge.from,
            to: edge.to,
            retire_eligible_after_ms: edge.retire_eligible_after_ms,
            now_ms: edge.now_ms,
        };
        match timed_txn(
            "transition_pool",
            self.store.tx_transition_pool_status(&input),
        )
        .await
        {
            Ok(TransitionOutcome::Applied) => Ok(true),
            Ok(TransitionOutcome::StaleFence | TransitionOutcome::Superseded) => Ok(false),
            Err(
                WarmPoolV2StoreError::Transition(_)
                | WarmPoolV2StoreError::StaleFence
                | WarmPoolV2StoreError::Superseded
                | WarmPoolV2StoreError::NotFound,
            ) => Ok(false),
            Err(error) => Err(map_store_err(error)),
        }
    }

    async fn record_reconcile(
        &self,
        pool_id: &str,
        lease: &PoolOpLease,
        binding: Option<&NativePoolBinding>,
        failure: Option<&str>,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2Error> {
        let Some(current) = self
            .store
            .get_target(pool_id)
            .await
            .map_err(map_store_err)?
        else {
            return Ok(false);
        };
        if current
            .target
            .op_lease
            .as_ref()
            .is_none_or(|held| held.op_fence != lease.op_fence || held.op_id != lease.op_id)
        {
            return Ok(false);
        }
        let observation = ReconcileObservation {
            observed_ready_replicas: current.observed_ready_replicas,
            observed_spec_replicas: current.target.target_replicas,
            binding: binding.cloned(),
            last_error: failure.map(str::to_owned),
            clear_op_lease_on_success: failure.is_none(),
            settle_admin_op: None,
            now_ms,
        };
        let record = self.store.tx_record_reconcile_observation(
            pool_id,
            lease.op_fence,
            current.target.status,
            &observation,
        );
        let outcome = timed_txn("record_reconcile", record)
            .await
            .map_err(map_store_err)?;
        Ok(outcome == TransitionOutcome::Applied)
    }

    async fn admit_admin_write(
        &self,
        write: &AdminPoolWrite,
        ready: &crate::store::warm_pools_v2::types::PoolReadyCount<'_>,
    ) -> Result<AdminAdmission, WarmPoolV2Error> {
        let req = AdminPoolWriteRequest {
            subject: write.caller_subject.clone(),
            route: write.route.to_owned(),
            idempotency_key: write.idempotency_key.clone(),
            payload_digest_override: Some(write.payload_digest.clone()),
            pool_id: write.pool_id.clone(),
            op_id: self.next_op_id("admin-op"),
            owner_member: write.owner_member.clone(),
            kind: write.kind()?,
            expected_revision: write.expected_revision,
            configuration: write.configuration.clone(),
            now_ms: write.now_ms,
        };
        let admit = self.store.tx_admin_admit_pool_op(&req, ready);
        match timed_txn("admin_admit", admit)
            .await
            .map_err(map_store_err)?
        {
            AdminAdmitOutcome::Accepted {
                target,
                is_replay,
                disabled_pool,
            } => {
                if write.route == CONFIGURE_ROUTE && !is_replay {
                    commit_events::pool_selected(
                        &target.target,
                        &req.subject,
                        disabled_pool.as_ref(),
                    );
                }
                Ok(AdminAdmission::Written {
                    record: self.project_target(target)?,
                    status: layer1_public::rest::admin::warm_pools::AdminWriteStatus::Accepted202,
                    disabled_pool,
                    replay: is_replay,
                })
            }
            AdminAdmitOutcome::SettledReplay {
                target,
                outcome,
                disabled_pool,
            } => {
                tracing::debug!(pool_id = %outcome.pool_id, status_code = outcome.status_code, "warm pool v2 admin write settled replay");
                Ok(AdminAdmission::Written {
                    record: self.project_target(target)?,
                    status: layer1_public::rest::admin::warm_pools::AdminWriteStatus::Ok200,
                    disabled_pool,
                    replay: true,
                })
            }
            AdminAdmitOutcome::Ambiguous => Ok(AdminAdmission::Ambiguous),
            AdminAdmitOutcome::PayloadMismatch => Ok(AdminAdmission::PayloadMismatch),
            AdminAdmitOutcome::RevisionConflict => Ok(AdminAdmission::RevisionConflict),
            AdminAdmitOutcome::NotFound => Ok(AdminAdmission::NotFound),
            AdminAdmitOutcome::PoolNotWritable { status } => {
                Ok(AdminAdmission::NotWritable(status))
            }
        }
    }
}
