//! MongoDB `PreparedBufferPort` adapter over `native_prepared_sandboxes` for `NativePreparedWorkerV2`.

use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};

use cma_pools::{prepared_plan_set::prepared_release_matches, prepared_slot_target_capacity};
use futures_util::TryStreamExt as _;
use layer2_core::released_runtime::ReleasedLane;
use layer2_core::{now_rfc3339, rfc3339_at};
use layer2_core::{sandbox::WarmSandboxState, warm_pool::WarmPoolLane, SandboxId};
use layer3_adapter::HomeVolumeRequest;
use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    Collection,
};

use super::prepared_predecessor::{
    extract_slot_image, parse_slot_state, recover_lane_predecessors, thin_reservation_filter,
};
use super::prepared_surplus::{
    extract_slot_identity, fence_lane_release_in_session, resolve_pool_identity_from_store,
    retire_generation_mismatched_slots, retire_surplus_slots,
};
use super::{MongoWarmPoolV2Store, WarmPoolV2Store, WarmPoolV2StoreError};
use crate::sandbox::native_prepared::{
    worker_v2::{
        PreparedBufferPort, PreparedPoolIdentity, PreparedSlotAdoption, PreparedSlotSummary,
    },
    PreparedPlans, PreparedReservationRunner,
};
use crate::store::sandbox_mongo::MongoSandboxStore;

#[path = "prepared_plan.rs"]
mod prepared_plan;

/// Durable prepared-buffer adapter reading and updating `native_prepared_sandboxes`.
pub(crate) struct MongoPreparedBufferPort {
    native_prepared: Collection<Document>,
    reservations: Arc<MongoSandboxStore>,
    pools: Arc<MongoWarmPoolV2Store>,
    plans: PreparedPlans,
    worker: PreparedReservationRunner,
}

impl MongoPreparedBufferPort {
    pub(crate) fn for_sandbox_store(
        store: Arc<MongoSandboxStore>,
        pools: Arc<MongoWarmPoolV2Store>,
        plans: PreparedPlans,
        adapter: Arc<dyn layer3_adapter::SandboxAdapter>,
        deployment_id: &str,
    ) -> Self {
        Self {
            native_prepared: store.native_prepared.clone(),
            worker: PreparedReservationRunner::new(adapter, deployment_id),
            reservations: store,
            pools,
            plans,
        }
    }

    pub(super) fn native_prepared(&self) -> &Collection<Document> {
        &self.native_prepared
    }

    pub(super) fn reservations(&self) -> &Arc<MongoSandboxStore> {
        &self.reservations
    }

    pub(super) fn pools(&self) -> &Arc<MongoWarmPoolV2Store> {
        &self.pools
    }

    // formal: blocked — Read the actual release snapshot, then keep its matching lane. | Layer 3 release snapshot and application store | prepared_release_matches compares the requested image to the actual captured lane with no fallback. | sandbox::worker_tests::native_prepared_cold_am_tests::v2_ready_tests::production_v2_refill_reaches_ready_and_transfers_exact_workspace_and_home
    pub(super) fn current_release(
        &self,
        lane: WarmPoolLane,
        image: &str,
    ) -> Result<(layer3_adapter::ReleasedRuntime, ReleasedLane), String> {
        let release = self.reservations.released_runtime();
        let released_lane = prepared_release_matches(
            lane,
            release.agent.as_str(),
            release.machine.as_deref(),
            image,
        )
        .map_err(|_| "prepared lane release changed")?;
        Ok((release, released_lane))
    }
}

#[async_trait::async_trait]
impl PreparedBufferPort for MongoPreparedBufferPort {
    fn accepts_release(&self, lane: WarmPoolLane, image: &str) -> bool {
        self.current_release(lane, image).is_ok()
    }

    async fn list_lane_slots(
        &self,
        lane: WarmPoolLane,
    ) -> Result<Vec<PreparedSlotSummary>, String> {
        let filter = doc! {
            "machine": lane_channel(lane),
            "$or": [
                {"kind":"reservation",
                "record.payload.home.receipt.native_authority":{"$type":"object"},
                "state":{"$in":["preparing", "installing", "ready", "retiring"]}},
                thin_reservation_filter(),
            ],
        };
        let mut cursor = self
            .native_prepared
            .find(filter)
            .await
            .map_err(|error| error.to_string())?;
        let mut slots = Vec::new();
        while let Some(doc) = cursor.try_next().await.map_err(|error| error.to_string())? {
            let Ok(id) = doc.get_str("_id") else {
                continue;
            };
            if !doc.contains_key("record") {
                slots.push(PreparedSlotSummary {
                    sandbox_id: SandboxId(id.to_owned()),
                    state: WarmSandboxState::Retiring,
                    image: doc.get_str("image").unwrap_or_default().to_owned(),
                    pool_id: None,
                    template_name: None,
                    pool_uid: None,
                    template_uid: None,
                });
                continue;
            }
            let Some(state) = doc.get_str("state").ok().and_then(parse_slot_state) else {
                continue;
            };
            let image = extract_slot_image(&doc).unwrap_or_default();
            let ident = extract_slot_identity(&doc);
            slots.push(PreparedSlotSummary {
                sandbox_id: SandboxId(id.to_owned()),
                state,
                image,
                pool_id: ident.pool_id,
                template_name: ident.template_name,
                pool_uid: ident.pool_uid,
                template_uid: ident.template_uid,
            });
        }
        Ok(slots)
    }

    async fn resolve_pool_identity(
        &self,
        lane: WarmPoolLane,
        active_image: &str,
        release_seq: u64,
        active_pool_id: &str,
    ) -> Result<Option<PreparedPoolIdentity>, String> {
        resolve_pool_identity_from_store(self, lane, active_image, release_seq, active_pool_id)
            .await
    }

    async fn sync_target(
        &self,
        lane: WarmPoolLane,
        active_image: &str,
        target: usize,
    ) -> Result<(), String> {
        self.sync_plan(lane, active_image, target).await
    }

    async fn mark_old_image_slot_retiring(
        &self,
        lane: WarmPoolLane,
        active_image: &str,
        identity: &PreparedPoolIdentity,
        sandbox_id: &SandboxId,
    ) -> Result<bool, String> {
        let (release, released_lane) = self.current_release(lane, active_image)?;
        let now_ms = DateTime::now().timestamp_millis();
        let filter = doc! {
            "_id": sandbox_id.as_str(),
            "kind": "reservation",
            "machine": lane_channel(lane),
            "record.plan.warm.runtime_version": {"$ne": active_image},
            "state": {"$in": ["preparing", "installing", "ready"]},
            "record.ownership": Bson::Null,
        };
        let update = doc! {
            "$inc": {"revision": 1_i64, "record.payload.revision": 1_i64},
            "$set": {
                "state": "retiring",
                "record.payload.state": "retiring",
                "retire_reason": "lane_release_cutover",
                "updated_at_ms": now_ms,
                "check_after": now_rfc3339(),
            },
            "$unset": { "workspace_completion_v1": "" }
        };
        self.pools
            .run_snapshot_tx(|session, _| {
                let (release, filter, update) = (&release, &filter, &update);
                Box::pin(async move {
                    self.reservations
                        .fence_released_admission(release, released_lane, &mut *session)
                        .await
                        .map_err(|_| WarmPoolV2StoreError::Conflict("prepared_release_changed"))?;
                    fence_lane_release_in_session(self, lane, active_image, identity, session)
                        .await?;
                    let Some(row) = self
                        .native_prepared
                        .find_one_and_update(filter.clone(), update.clone())
                        .session(&mut *session)
                        .await?
                    else {
                        return Ok(false);
                    };
                    self.pools
                        .outbox
                        .upsert_prepared_home_release_from_doc(session, sandbox_id, &row, now_ms)
                        .await?;
                    Ok(true)
                })
            })
            .await
            .map_err(|error| error.to_string())
    }

    async fn mark_generation_mismatched_slots_retiring(
        &self,
        lane: WarmPoolLane,
        active_image: &str,
        identity: &PreparedPoolIdentity,
        desired: usize,
    ) -> Result<usize, String> {
        retire_generation_mismatched_slots(self, lane, active_image, identity, desired).await
    }

    async fn mark_excess_slots_retiring(
        &self,
        lane: WarmPoolLane,
        active_image: &str,
        identity: &PreparedPoolIdentity,
        desired: usize,
    ) -> Result<usize, String> {
        retire_surplus_slots(self, lane, active_image, identity, desired).await
    }

    async fn reserve_home_request(
        &self,
        lane: WarmPoolLane,
        image: &str,
        sandbox: &SandboxId,
    ) -> Result<HomeVolumeRequest, String> {
        let (_, plan) = self.selected_plan(lane, image).await?;
        let plan = plan.ok_or_else(|| "prepared refill has no lane plan".to_owned())?;
        self.worker
            .reserve_home_request(sandbox, &plan)
            .await
            .map_err(|error| error.to_string())
    }

    async fn commit_claimed_slot(
        &self,
        _: &dyn WarmPoolV2Store,
        slot: PreparedSlotAdoption<'_>,
    ) -> Result<Option<String>, String> {
        let (selected, plan) = self.selected_plan(slot.lane, slot.image).await?;
        let selected = selected
            .filter(|s| s.replicas > 0 && s.id == slot.claim.pool_id)
            .ok_or("prepared selection changed")?;
        let plan = plan.ok_or_else(|| "prepared refill has no lane plan".to_owned())?;
        let row = plan
            .adopted_slot_document(slot.sandbox_id, slot.authority, &now_rfc3339())
            .map_err(|error| error.to_string())?;
        let claim = slot.claim;
        let lease = cma_pools::plan_prepared_pool_claim_lease(
            &claim.claim_key,
            &claim.pool_id,
            slot.sandbox_id.as_str(),
            &claim.claim_name,
            &claim.op_id,
            claim.op_fence,
        )
        .ok_or_else(|| WarmPoolV2StoreError::Invalid("op_fence").to_string())?;
        let (release, released_lane) = self.current_release(slot.lane, slot.image)?;
        if claim.pool_id != slot.authority.pool_id
            || super::layer3_bridge::normalize_k8s_claim_name(&claim.claim_name)
                != slot.authority.claim_name
        {
            return Err("prepared adoption differs from its claim guard".into());
        }
        let target_id = target_document_id(slot.lane);
        let plan = mongodb::bson::serialize_to_bson(&plan).map_err(|error| error.to_string())?;
        let live = doc! {
            "kind":"reservation",
            "record.plan":&plan,
            "state":{"$in":["preparing","installing","ready"]},
        };
        let _pool_guard = self.pools.outbox.writes.lock_pool(&claim.pool_id).await;
        self.pools
            .run_snapshot_tx(|session, _| {
                let row = &row;
                let selected = &selected;
                let lease = &lease;
                let live = &live;
                let plan = &plan;
                let release = &release;
                Box::pin(async move {
                    self.reservations
                        .fence_released_admission(release, released_lane, &mut *session)
                        .await
                        .map_err(|_| WarmPoolV2StoreError::Conflict("prepared_release_changed"))?;
                    self.fence_selected(selected, session).await?;
                    if !self
                        .pools
                        .pools
                        .has_prepared_claim_lease_in_session(lease, &mut *session)
                        .await?
                    {
                        return Err(WarmPoolV2StoreError::StaleFence);
                    }
                    let target = self
                        .native_prepared
                        .find_one_and_update(
                            doc! {"_id":target_id,"kind":"target","target":{"$gt":0},"plan":plan},
                            doc! {"$inc":{"fence":1_i64}},
                        )
                        .session(&mut *session)
                        .await?
                        .ok_or(WarmPoolV2StoreError::Conflict("prepared_target_changed"))?;
                    let capacity = prepared_slot_target_capacity(
                        slot.lane,
                        crate::store::sandbox_mongo::DOCUMENT_SCHEMA_VERSION,
                        plan,
                        &target,
                    )
                    .ok_or(WarmPoolV2StoreError::Invalid("prepared_target_capacity"))?;
                    let count = self
                        .native_prepared
                        .count_documents(live.clone())
                        .session(&mut *session)
                        .await?;
                    if count >= capacity {
                        return Err(WarmPoolV2StoreError::Conflict("prepared_target_full"));
                    }
                    self.native_prepared
                        .insert_one(row.clone())
                        .session(&mut *session)
                        .await?;
                    self.pools
                        .detach_lease_and_clear_guard_in_session(
                            session,
                            &claim.claim_key,
                            &claim.debt_key,
                            Some(&claim.pool_id),
                            slot.now_ms,
                        )
                        .await
                })
            })
            .await
            .map_err(|error| error.to_string())
    }

    async fn advance_lane(
        &self,
        lane: WarmPoolLane,
        image: &str,
        target: usize,
    ) -> Result<bool, String> {
        recover_lane_predecessors(&self.pools, &self.native_prepared, lane).await?;
        if self.accepts_release(lane, image) {
            self.sync_plan(lane, image, target).await?;
        }
        self.run_lane_work_steps(lane).await
    }
}

impl MongoPreparedBufferPort {
    async fn run_lane_work_steps(&self, lane: WarmPoolLane) -> Result<bool, String> {
        // Each step acquires Mongo custody again and commits before the next effect.
        let machine = lane.is_machine();
        let mut progressed = false;
        for _ in 0..12 {
            let at = now_rfc3339();
            let until = rfc3339_at(SystemTime::now() + Duration::from_secs(60));
            let Some(first) = self
                .reservations
                .claim_prepared_lane_work(&at, &until, machine)
                .await
                .map_err(|error| error.to_string())?
            else {
                break;
            };
            if first.record.state == WarmSandboxState::Retiring {
                let mut batch = vec![first];
                for _ in 0..7 {
                    let Some(next) = self
                        .reservations
                        .claim_prepared_lane_retiring(&at, &until, machine)
                        .await
                        .map_err(|error| error.to_string())?
                    else {
                        break;
                    };
                    batch.push(next);
                }
                let outcomes = futures_util::future::join_all(
                    batch
                        .into_iter()
                        .map(|claim| self.worker.run_claim(&self.reservations, claim)),
                )
                .await;
                for outcome in outcomes {
                    outcome.map_err(|error| error.to_string())?;
                }
            } else {
                self.worker
                    .run_claim(&self.reservations, first)
                    .await
                    .map_err(|error| error.to_string())?;
            }
            progressed = true;
        }
        Ok(progressed)
    }
}

pub(super) use cma_pools::prepared_target_document_id as target_document_id;

pub(super) fn lane_channel(lane: WarmPoolLane) -> Bson {
    if lane.is_machine() {
        Bson::Boolean(true)
    } else {
        Bson::Document(doc! { "$ne": true })
    }
}
