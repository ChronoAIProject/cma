//! Lane release bootstrap seeding, candidate abort, default retargeting, and shard-scoped queries.

use cma_am_mongo_primitives::guarded::{transition_with_fence, TransitionOutcome};
use cma_pools::reconcile_pool_policy::{
    plan_candidate_withdrawal, plan_withdrawn_candidate_drain, CandidateWithdrawal,
};
use cma_pools::{
    claim_cleanup_policy::pool_write_matched,
    lane_default::{first_image, retarget_keeps_operator, retarget_request_valid},
    writable_shape_scan::{ShapeFit, StoredShape, WritableShapeScan, WritableShapeStep},
    WritablePoolShape,
};
use futures_util::TryStreamExt as _;
use layer2_core::warm_pool::{
    LaneRelease, WarmPoolLane, WarmPoolStatus, LANE_RELEASE_ACTIVE_STATUS,
};
use layer3_adapter::agent_sandbox::{NativePoolConfiguration, NativePoolPodPolicy, NativePoolSpec};
use mongodb::bson::{doc, Bson};

use super::{
    documents::{decode_lane_release, decode_target, encode_lane_release, signed_u64},
    LaneReleaseDoc, MongoWarmPoolV2Store, WarmPoolV2StoreError,
};

impl MongoWarmPoolV2Store {
    /// Idempotently seed both `agent` and `machine` `lane_releases` documents without DDL.
    // formal: blocked — Write the two lanes if they are missing, and read them back. | mongodb::Collection | cma_pools::lane_default::first_image chooses the image. A stored lane stays, because the write only inserts. | store::warm_pools_v2::tests::release_admin_txn_tests::lane_bootstrap_staging_preemption_promotion_and_expiry_work_atomically
    pub(super) async fn bootstrap_seed_lane_releases_impl(
        &self,
        agent_image: Option<&str>,
        machine_image: Option<&str>,
        now_ms: i64,
    ) -> Result<Vec<LaneReleaseDoc>, WarmPoolV2StoreError> {
        let mut results = Vec::with_capacity(2);
        for (lane, image) in [
            (WarmPoolLane::Agent, agent_image),
            (WarmPoolLane::Machine, machine_image),
        ] {
            let mut release = LaneRelease::bootstrap(lane);
            release.active_image = first_image(image).map(str::to_owned);
            let seed_doc = LaneReleaseDoc {
                release,
                candidate_target_replicas: None,
                updated_at_ms: now_ms,
            };
            let encoded = encode_lane_release(&seed_doc)?;
            self.lane_releases
                .update_one(
                    doc! { "_id": lane.as_str() },
                    doc! { "$setOnInsert": encoded },
                )
                .upsert(true)
                .await?;
            let persisted = self
                .lane_releases
                .find_one(doc! { "_id": lane.as_str() })
                .await?
                .ok_or(WarmPoolV2StoreError::NotFound)?;
            results.push(decode_lane_release(&persisted)?);
        }
        Ok(results)
    }

    #[cfg(test)]
    pub(super) async fn tx_abort_expired_candidate_impl(
        &self,
        lane: WarmPoolLane,
        expected_lane_fence: u64,
        candidate_pool_id: &str,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2StoreError> {
        self.tx_abort_lane_candidate_inner(
            lane,
            None,
            Some(expected_lane_fence),
            candidate_pool_id,
            true,
            now_ms,
        )
        .await
    }

    /// Abort a staged candidate (for either 900s expiry or superseding release),
    /// with `expected_release_seq` guarding against a concurrent release.
    pub(super) async fn tx_abort_lane_candidate_impl(
        &self,
        lane: WarmPoolLane,
        expected_release_seq: u64,
        candidate_pool_id: &str,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2StoreError> {
        self.tx_abort_lane_candidate_inner(
            lane,
            Some(expected_release_seq),
            None,
            candidate_pool_id,
            false,
            now_ms,
        )
        .await
    }

    // formal: blocked — Withdraw one staged candidate and start draining its pool. | mongodb::ClientSession | cma_pools::reconcile_pool_policy::plan_candidate_withdrawal and plan_withdrawn_candidate_drain decide. | store::warm_pools_v2::tests::release_admin_txn_tests::a_candidate_is_withdrawn_only_at_its_own_release_sequence
    async fn tx_abort_lane_candidate_inner(
        &self,
        lane: WarmPoolLane,
        expected_release_seq: Option<u64>,
        expected_lane_fence: Option<u64>,
        candidate_pool_id: &str,
        require_expired: bool,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2StoreError> {
        let withdrawal = |release: Option<&LaneRelease>| {
            plan_candidate_withdrawal(
                release,
                expected_release_seq,
                expected_lane_fence,
                candidate_pool_id,
                require_expired,
                now_ms,
            )
        };
        if withdrawal(None) == CandidateWithdrawal::InvalidId {
            return Err(WarmPoolV2StoreError::Invalid("candidate_pool_id"));
        }

        self.run_snapshot_tx(|tx, _| {
            Box::pin(async move {
                let raw_lane = self
                    .lane_releases
                    .find_one(doc! { "_id": lane.as_str() })
                    .session(&mut *tx)
                    .await?
                    .ok_or(WarmPoolV2StoreError::NotFound)?;
                let current_lane = decode_lane_release(&raw_lane)?;
                let lane_mutation = doc! {
                    "$set": {
                        "candidate": Bson::Null,
                        "updated_at_ms": now_ms,
                    }
                };
                match withdrawal(Some(&current_lane.release)) {
                    CandidateWithdrawal::InvalidId
                    | CandidateWithdrawal::ReadLane
                    | CandidateWithdrawal::Refuse => return Ok(false),
                    CandidateWithdrawal::Fenced(fence) => match transition_with_fence(
                        &self.lane_releases,
                        tx,
                        lane.as_str(),
                        fence,
                        LANE_RELEASE_ACTIVE_STATUS,
                        lane_mutation,
                    )
                    .await?
                    {
                        TransitionOutcome::Applied => {}
                        TransitionOutcome::StaleFence => {
                            return Err(WarmPoolV2StoreError::StaleFence);
                        }
                        TransitionOutcome::Superseded => {
                            return Err(WarmPoolV2StoreError::Superseded);
                        }
                    },
                    CandidateWithdrawal::AtReleaseSequence(release_seq) => {
                        let seq_i64 = signed_u64(release_seq, "release_seq")?;
                        let res = self
                            .lane_releases
                            .update_one(
                                doc! {
                                    "_id": lane.as_str(),
                                    "status": LANE_RELEASE_ACTIVE_STATUS,
                                    "release_seq": seq_i64,
                                    "candidate.pool_id": candidate_pool_id,
                                },
                                lane_mutation,
                            )
                            .session(&mut *tx)
                            .await?;
                        if !pool_write_matched(res.matched_count) {
                            return Ok(false);
                        }
                    }
                }

                if let Some(cand_raw) = self
                    .targets
                    .find_one(doc! { "_id": candidate_pool_id })
                    .session(&mut *tx)
                    .await?
                {
                    let cand_doc = decode_target(&cand_raw)?;
                    if let Some((from, last_op_fence)) = plan_withdrawn_candidate_drain(
                        cand_doc.target.status,
                        cand_doc
                            .target
                            .op_lease
                            .as_ref()
                            .map(|lease| lease.op_fence),
                        cand_doc.last_op_fence,
                    ) {
                        let _ = self
                            .targets
                            .update_one(
                                doc! {
                                    "_id": candidate_pool_id,
                                    "status": from.as_str(),
                                },
                                doc! {
                                    "$set": {
                                        "status": WarmPoolStatus::Draining.as_str(),
                                        "target_replicas": 0_i64,
                                        "retire_eligible_after_ms": now_ms,
                                        "op_lease": Bson::Null,
                                        "last_op_fence": signed_u64(last_op_fence, "last_op_fence")?,
                                        "updated_at_ms": now_ms,
                                    },
                                    "$inc": { "revision": 1_i64 },
                                },
                            )
                            .session(&mut *tx)
                            .await?;
                    }
                }
                Ok(true)
            })
        })
        .await
    }

    /// Update an active lane default pool's `target_replicas` in place.
    // formal: blocked — Set the size of the active default pool in one transaction. | mongodb::ClientSession | cma_pools::lane_default::retarget_request_valid and retarget_keeps_operator decide. The filter names the lane, its default pool and the active status. | store::warm_pools_v2::tests::release_admin_txn_tests::the_size_of_an_operator_stays_when_the_default_is_retargeted
    pub(super) async fn tx_retarget_lane_default_impl(
        &self,
        lane: WarmPoolLane,
        pool_id: &str,
        target_replicas: u32,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2StoreError> {
        if !retarget_request_valid(pool_id, target_replicas) {
            return Err(WarmPoolV2StoreError::Invalid("retarget_lane_default_input"));
        }
        self.run_snapshot_tx(|tx, _| {
            Box::pin(async move {
                let Some(raw_lane) = self
                    .lane_releases
                    .find_one(doc! {
                        "_id": lane.as_str(),
                        "active_default_pool_id": pool_id,
                    })
                    .session(&mut *tx)
                    .await?
                else {
                    return Ok(false);
                };
                let release = decode_lane_release(&raw_lane)?.release;
                if !retarget_keeps_operator(release.active_operator_replicas, target_replicas) {
                    return Ok(false);
                }
                let updated = self
                    .targets
                    .update_one(
                        doc! {
                            "_id": pool_id,
                            "status": WarmPoolStatus::Active.as_str(),
                        },
                        doc! {
                            "$set": {
                                "target_replicas": i64::from(target_replicas),
                                "updated_at_ms": now_ms,
                            },
                            "$inc": { "revision": 1_i64 },
                        },
                    )
                    .session(&mut *tx)
                    .await?;
                Ok(pool_write_matched(updated.matched_count))
            })
        })
        .await
    }

    // formal: blocked — Read the lanes of the given shards in a fixed order. | mongodb::Cursor | the filter names the shards, and no shard reads nothing | store::warm_pools_v2::tests::release_admin_txn_tests::lane_bootstrap_staging_preemption_promotion_and_expiry_work_atomically
    pub(super) async fn list_owned_lane_releases_impl(
        &self,
        shards: &[u16],
    ) -> Result<Vec<LaneReleaseDoc>, WarmPoolV2StoreError> {
        if shards.is_empty() {
            return Ok(Vec::new());
        }
        let mut cursor = self.pools.native_lanes_for_shards(shards).await?;
        let mut rows = Vec::new();
        while let Some(doc) = cursor.try_next().await? {
            rows.push(decode_lane_release(&doc)?);
        }
        Ok(rows)
    }

    // formal: blocked — Read one lane. | mongodb::Collection | the filter names the lane, and no row is none | store::warm_pools_v2::tests::release_admin_txn_tests::lane_bootstrap_staging_preemption_promotion_and_expiry_work_atomically
    pub(super) async fn get_lane_release_impl(
        &self,
        lane: WarmPoolLane,
    ) -> Result<Option<LaneReleaseDoc>, WarmPoolV2StoreError> {
        let Some(raw) = self.pools.native_lane(lane).await? else {
            return Ok(None);
        };
        Ok(Some(decode_lane_release(&raw)?))
    }

    /// Resolve the authoritative writable WPv2 target (or next non-retired generation) for a
    /// direct Create's exact shape so retired generations are never selected or recreated.
    // formal: blocked — Hand every stored target of the image to one scan, in the order of the cursor, and return its answer. | mongodb::Cursor | cma_pools::writable_shape_scan::WritableShapeScan::{start, read, finish} decide over all targets. This function only compares the stored configuration and the binding with the request. | warm_pools_v2::tests::selectable_pool_tests::an_active_cold_pool_serves_before_a_newer_one
    pub(super) async fn resolve_writable_pool_for_shape_impl(
        &self,
        lane: WarmPoolLane,
        plan: &NativePoolConfiguration,
    ) -> Result<WritablePoolShape, WarmPoolV2StoreError> {
        let lane_release = self
            .get_lane_release_impl(lane)
            .await?
            .map(|doc| doc.release);
        let selected_id = lane_release
            .as_ref()
            .and_then(|r| r.active_default_pool_id.as_deref());
        let mut cursor = self
            .targets
            .find(doc! { "image": &plan.spec.image.uri })
            .await?;
        let fit = |spec: &NativePoolSpec, policy: &NativePoolPodPolicy| ShapeFit {
            generation: spec.generation,
            same_shape: spec.same_logical_shape(&plan.spec),
            same_policy: policy == &plan.pod_policy,
        };
        let mut scan = WritableShapeScan::start(lane, selected_id);
        while let Some(raw) = cursor.try_next().await? {
            let row = decode_target(&raw)?;
            scan = match scan.read(StoredShape {
                configuration: row
                    .configuration
                    .as_ref()
                    .map(|stored| fit(&stored.spec, &stored.pod_policy)),
                binding: row
                    .binding
                    .as_ref()
                    .map(|stored| fit(&stored.spec, &stored.pod_policy)),
                lane: row.target.lane(),
                mode: row.target.mode,
                status: row.target.status,
                replicas: row.target.target_replicas,
                pool_id: &row.target.pool_id,
            }) {
                WritableShapeStep::Found(answer) => return Ok(answer),
                WritableShapeStep::Read(next) => next,
            };
        }
        Ok(scan.finish())
    }
}
