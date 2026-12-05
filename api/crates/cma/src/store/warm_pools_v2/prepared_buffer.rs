//! MongoDB `PreparedBufferPort` adapter over `native_prepared_sandboxes` for `NativePreparedWorkerV2`.

use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};

use futures_util::TryStreamExt as _;
use layer2_core::released_runtime::ReleasedLane;
use layer2_core::{now_rfc3339, rfc3339_at};
use layer2_core::{sandbox::WarmSandboxState, warm_pool::WarmPoolLane, SandboxId};
use layer3_adapter::HomeVolumeRequest;
use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    Collection,
};

use super::prepared_predecessor::{recover_predecessor, thin_reservation_filter};
use super::{documents::signed_u64, MongoWarmPoolV2Store, WarmPoolV2Store, WarmPoolV2StoreError};
use crate::sandbox::native_prepared::{
    plan::PreparedPlans,
    worker_v2::{PreparedBufferPort, PreparedSlotAdoption, PreparedSlotSummary},
    PreparedReservationRunner,
};
use crate::store::sandbox_mongo::MongoSandboxStore;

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

    fn current_release(
        &self,
        lane: WarmPoolLane,
        image: &str,
    ) -> Result<(layer3_adapter::ReleasedRuntime, ReleasedLane), String> {
        let release = self.reservations.released_runtime();
        let (current, lane) = if lane.is_machine() {
            (release.machine.as_deref(), ReleasedLane::Machine)
        } else {
            (Some(release.agent.as_str()), ReleasedLane::Agent)
        };
        if current != Some(image) {
            return Err("prepared lane release changed".into());
        }
        Ok((release, lane))
    }

    async fn sync_plan(
        &self,
        lane: WarmPoolLane,
        image: &str,
        target: usize,
    ) -> Result<(), String> {
        let target = i32::try_from(target).map_err(|error| error.to_string())?;
        let plan = self.plans.for_release(lane, image)?;
        if target > 0 && plan.is_none() {
            return Err("prepared lane target lacks a plan".into());
        }
        let value = mongodb::bson::serialize_to_bson(&plan).map_err(|error| error.to_string())?;
        let id = if lane.is_machine() {
            "machine-target"
        } else {
            "target"
        };
        let spec = doc! {"kind":"target", "target":target, "plan":value,
        "document_schema_version":crate::store::sandbox_mongo::DOCUMENT_SCHEMA_VERSION};
        if self
            .native_prepared
            .find_one({
                let mut matched = spec.clone();
                matched.insert("_id", id);
                matched
            })
            .await
            .map_err(|error| error.to_string())?
            .is_some()
        {
            return Ok(());
        }
        let (release, released_lane) = self.current_release(lane, image)?;
        self.pools
            .run_snapshot_tx(|session, _| {
                let spec = &spec;
                let release = &release;
                Box::pin(async move {
                    self.reservations
                        .fence_released_admission(release, released_lane, &mut *session)
                        .await
                        .map_err(|_| WarmPoolV2StoreError::Conflict("prepared_release_changed"))?;
                    self.native_prepared
                        .update_one(doc! {"_id":id}, doc! {"$inc":{"fence":1_i64}, "$set":spec})
                        .upsert(true)
                        .session(session)
                        .await?;
                    Ok(())
                })
            })
            .await
            .map_err(|error| error.to_string())
    }
}

#[async_trait::async_trait]
impl PreparedBufferPort for MongoPreparedBufferPort {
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
                });
                continue;
            }
            let Some(state) = doc.get_str("state").ok().and_then(parse_slot_state) else {
                continue;
            };
            let image = extract_slot_image(&doc).unwrap_or_default();
            slots.push(PreparedSlotSummary {
                sandbox_id: SandboxId(id.to_owned()),
                state,
                image,
            });
        }
        Ok(slots)
    }

    async fn mark_slot_retiring(
        &self,
        lane: WarmPoolLane,
        active_image: &str,
        sandbox_id: &SandboxId,
    ) -> Result<(), String> {
        let (release, lane) = self.current_release(lane, active_image)?;
        let filter = doc! {
            "_id": sandbox_id.as_str(),
            "record.plan.warm.runtime_version": {"$ne":active_image},
            "state": {"$in":["preparing","installing","ready"]},
        };
        let update = doc! {
            "$inc": {"revision": 1_i64, "record.payload.revision": 1_i64},
            "$set": {
                "state": "retiring",
                "record.payload.state": "retiring",
                "retire_reason": "lane_release_cutover",
                "updated_at_ms": DateTime::now().timestamp_millis(),
                "check_after": now_rfc3339(),
            },
            "$unset": { "workspace_completion_v1": "" }
        };
        self.pools
            .run_snapshot_tx(|session, _| {
                let release = &release;
                let filter = &filter;
                let update = &update;
                Box::pin(async move {
                    self.reservations
                        .fence_released_admission(release, lane, &mut *session)
                        .await
                        .map_err(|_| WarmPoolV2StoreError::Conflict("prepared_release_changed"))?;
                    self.native_prepared
                        .update_one(filter.clone(), update.clone())
                        .session(session)
                        .await?;
                    Ok(())
                })
            })
            .await
            .map_err(|error| error.to_string())
    }

    async fn reserve_home_request(
        &self,
        lane: WarmPoolLane,
        image: &str,
        sandbox: &SandboxId,
    ) -> Result<HomeVolumeRequest, String> {
        let plan = self
            .plans
            .for_release(lane, image)?
            .ok_or_else(|| "prepared refill has no lane plan".to_owned())?;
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
        let plan = self
            .plans
            .for_release(slot.lane, slot.image)?
            .ok_or_else(|| "prepared refill has no lane plan".to_owned())?;
        let row = plan
            .adopted_slot_document(slot.sandbox_id, slot.authority, &now_rfc3339())
            .map_err(|error| error.to_string())?;
        let claim = slot.claim;
        let lease = doc! {"_id":&claim.claim_key, "pool_id":&claim.pool_id,
        "sandbox_id":slot.sandbox_id.as_str(), "owner_id":layer2_core::warm_pool::SYSTEM_WARM_POOL_OWNER_ID,
        "claim_name":&claim.claim_name, "op_id":&claim.op_id,
        "op_fence":signed_u64(claim.op_fence, "op_fence").map_err(|error| error.to_string())?};
        let (release, released_lane) = self.current_release(slot.lane, slot.image)?;
        if claim.pool_id != slot.authority.pool_id
            || super::layer3_bridge::normalize_k8s_claim_name(&claim.claim_name)
                != slot.authority.claim_name
        {
            return Err("prepared adoption differs from its claim guard".into());
        }
        let target_id = if slot.lane.is_machine() {
            "machine-target"
        } else {
            "target"
        };
        let plan = mongodb::bson::serialize_to_bson(&plan).map_err(|error| error.to_string())?;
        let live = doc! {
            "kind":"reservation",
            "record.plan":&plan,
            "state":{"$in":["preparing","installing","ready"]},
        };
        self.pools
            .run_snapshot_tx(|session, _| {
                let row = &row;
                let lease = &lease;
                let live = &live;
                let plan = &plan;
                let release = &release;
                Box::pin(async move {
                    self.reservations
                        .fence_released_admission(release, released_lane, &mut *session)
                        .await
                        .map_err(|_| WarmPoolV2StoreError::Conflict("prepared_release_changed"))?;
                    let held = self
                        .pools
                        .claim_leases
                        .find_one(lease.clone())
                        .session(&mut *session)
                        .await?;
                    if held.is_none() {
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
                    let capacity = target
                        .get_i32("target")
                        .ok()
                        .and_then(|value| u64::try_from(value).ok())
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
    ) -> Result<(), String> {
        let mut predecessor = thin_reservation_filter();
        predecessor.insert("machine", lane_channel(lane));
        let mut rows = self
            .native_prepared
            .find(predecessor)
            .await
            .map_err(|error| error.to_string())?;
        while let Some(row) = rows.try_next().await.map_err(|error| error.to_string())? {
            recover_predecessor(
                &self.pools,
                &self.native_prepared,
                &row,
                DateTime::now().timestamp_millis(),
            )
            .await
            .map_err(|error| error.to_string())?;
        }
        self.sync_plan(lane, image, target).await?;
        // Each step acquires Mongo custody again and commits before the next effect.
        let machine = lane.is_machine();
        for _ in 0..12 {
            let at = now_rfc3339();
            let until = rfc3339_at(SystemTime::now() + Duration::from_secs(60));
            let Some(claim) = self
                .reservations
                .claim_prepared_lane_work(&at, &until, machine)
                .await
                .map_err(|error| error.to_string())?
            else {
                break;
            };
            self.worker
                .run_claim(&self.reservations, claim)
                .await
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}

fn lane_channel(lane: WarmPoolLane) -> Bson {
    if lane.is_machine() {
        Bson::Boolean(true)
    } else {
        Bson::Document(doc! { "$ne": true })
    }
}

fn parse_slot_state(raw: &str) -> Option<WarmSandboxState> {
    match raw {
        "preparing" => Some(WarmSandboxState::Preparing),
        "installing" => Some(WarmSandboxState::Bootstrapping),
        "retiring" => Some(WarmSandboxState::Retiring),
        "ready" => Some(WarmSandboxState::Ready),
        _ => None,
    }
}

fn extract_slot_image(doc: &Document) -> Option<String> {
    doc.get_document("record")
        .ok()
        .and_then(|record| record.get_document("payload").ok())
        .and_then(|payload| payload.get_document("plan").ok())
        .and_then(|plan| plan.get_str("runtime_version").ok())
        .map(str::to_owned)
}
