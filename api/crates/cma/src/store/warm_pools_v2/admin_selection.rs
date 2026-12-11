//! An operator changes the serving slot directly. The lane, targets and receipt share one transaction.
use super::{
    documents::{
        decode_lane_release, decode_target, encode_target, signed_u64, PendingAdminSettlement,
    },
    lease_ops::clear_pool_lease_and_advance_fence,
    types::{DisabledWarmPool, PoolReadyCount},
    AdminAdmitOutcome, AdminPoolWriteKind, AdminPoolWriteRequest, MongoWarmPoolV2Store,
    WarmPoolTargetDoc, WarmPoolV2StoreError,
};
use cma_am_mongo_primitives::guarded::PreemptionOutcome;
use layer2_core::warm_pool::{
    pool_shard_id, LaneRelease, WarmPoolLane, WarmPoolMode, WarmPoolStatus, WarmPoolTarget,
    MAX_TARGET_REPLICAS,
};
use mongodb::{
    bson::{doc, Bson},
    ClientSession,
};

impl MongoWarmPoolV2Store {
    pub(super) async fn create_selected(
        &self,
        tx: &mut ClientSession,
        req: &AdminPoolWriteRequest,
        pending: Option<&PendingAdminSettlement>,
        ready: &PoolReadyCount<'_>,
    ) -> Result<
        Result<(WarmPoolTargetDoc, Option<DisabledWarmPool>), AdminAdmitOutcome>,
        WarmPoolV2StoreError,
    > {
        let AdminPoolWriteKind::Create {
            prepared_slots,
            image,
            lane,
            target_replicas,
            isolation_profile_sha256,
        } = &req.kind
        else {
            return Err(WarmPoolV2StoreError::Invalid("create selected pool"));
        };
        if prepared_slots.is_some_and(|slots| slots > 2)
            || image.is_empty()
            || !(1..=MAX_TARGET_REPLICAS).contains(target_replicas)
        {
            return Err(WarmPoolV2StoreError::Invalid("selected pool target"));
        }
        let release = self.admin_lane(tx, *lane).await?;
        let previous = match &release.active_default_pool_id {
            Some(id) => {
                let raw = self
                    .targets
                    .find_one(doc! {"_id":id})
                    .session(&mut *tx)
                    .await?
                    .ok_or(WarmPoolV2StoreError::NotFound)?;
                let row = decode_target(&raw)?;
                if row.target.lane() != *lane
                    || row.target.mode != WarmPoolMode::LaneDefault
                    || release.active_image.as_ref() != Some(&row.image)
                    || !matches!(
                        row.target.status,
                        WarmPoolStatus::Active | WarmPoolStatus::Preparing
                    )
                {
                    return Ok(Err(AdminAdmitOutcome::Ambiguous));
                }
                Some(row)
            }
            None => None,
        };
        if release
            .active_image
            .as_ref()
            .is_some_and(|active| active != image)
        {
            return Ok(Err(AdminAdmitOutcome::RevisionConflict));
        }
        let mut legacy = doc! {"lane_machine":lane.is_machine(),"mode":WarmPoolMode::OperatorCustom.as_str(),
        "status":{"$in":["active","preparing"]},"target_replicas":{"$gt":0_i64}};
        if let Some(active_image) = &release.active_image {
            legacy.insert("image", active_image);
        }
        if previous
            .as_ref()
            .is_none_or(|row| row.target.target_replicas == 0)
            && self
                .targets
                .find_one(legacy)
                .projection(doc! {"_id":1})
                .session(&mut *tx)
                .await?
                .is_some()
        {
            return Ok(Err(AdminAdmitOutcome::Ambiguous));
        }
        let same = previous
            .as_ref()
            .is_some_and(|row| row.target.pool_id == req.pool_id);
        let config = req
            .configuration
            .as_ref()
            .ok_or(WarmPoolV2StoreError::Invalid("selected configuration"))?;
        if prepared_slots.is_some_and(|slots| slots > 0) && !config.spec.home.mounts_full_home() {
            return Err(WarmPoolV2StoreError::Invalid("prepared pool home"));
        }
        if config.config_sha256 != req.pool_id
            || &config.spec.image.uri != image
            || config.spec.cpu_millis == 0
            || config.spec.memory_mib == 0
        {
            return Err(WarmPoolV2StoreError::Invalid(
                "selected configuration identity",
            ));
        }
        let existing = if same {
            previous.clone()
        } else {
            self.targets
                .find_one(doc! {"_id": &req.pool_id})
                .session(&mut *tx)
                .await?
                .as_ref()
                .map(decode_target)
                .transpose()?
        };
        if existing.as_ref().is_some_and(|row| {
            row.target.lane() != *lane
                || !matches!(
                    row.target.status,
                    WarmPoolStatus::Preparing | WarmPoolStatus::Active
                )
                || !match &row.configuration {
                    Some(stored) => stored == config,
                    None => row.binding.as_ref().is_some_and(|binding| {
                        binding.config_sha256 == config.config_sha256
                            && binding.spec == config.spec
                            && binding.pod_policy == config.pod_policy
                    }),
                }
        }) {
            return Ok(Err(AdminAdmitOutcome::RevisionConflict));
        }

        let disabled = if let Some(old) = previous
            .as_ref()
            .filter(|old| !same && old.target.target_replicas > 0)
        {
            let (old_spec, hash) = old
                .configuration
                .as_ref()
                .map(|c| (&c.spec, &c.config_sha256))
                .or_else(|| old.binding.as_ref().map(|b| (&b.spec, &b.config_sha256)))
                .ok_or(WarmPoolV2StoreError::Invalid("previous pool configuration"))?;
            if hash != &old.target.pool_id || old_spec.image.uri != old.image {
                return Err(WarmPoolV2StoreError::Invalid("previous pool identity"));
            }
            let snapshot = DisabledWarmPool {
                id: old.target.pool_id.clone(),
                cpu_millis: old_spec.cpu_millis,
                memory_mib: old_spec.memory_mib,
                target_replicas: old.target.target_replicas,
                ready_replicas: ready(&old.target.pool_id),
            };
            // Exactly the zero-target mutation used by PUT Disable. Claims keep their custody.
            self.apply_resize_in_session(tx, req, old, 0, None, None)
                .await?
                .ok_or(WarmPoolV2StoreError::Superseded)?;
            Some(snapshot)
        } else {
            None
        };
        let slots = prepared_slots
            .or_else(|| previous.as_ref().and_then(|row| row.prepared_slots))
            .unwrap_or(0);
        let seq = self
            .write_selection(
                tx,
                &release,
                &req.pool_id,
                image,
                *target_replicas,
                req.now_ms,
            )
            .await?;
        if let Some(current) = existing {
            let row = self
                .apply_resize_in_session(
                    tx,
                    req,
                    &current,
                    *target_replicas,
                    pending,
                    Some((seq, Some(slots))),
                )
                .await?
                .ok_or(WarmPoolV2StoreError::Superseded)?;
            return Ok(Ok((row, disabled)));
        }
        let row = WarmPoolTargetDoc {
            prepared_slots: Some(slots),
            target: WarmPoolTarget {
                pool_id: req.pool_id.clone(),
                shard_id: pool_shard_id(&req.pool_id),
                lane_machine: lane.is_machine(),
                mode: WarmPoolMode::LaneDefault,
                status: WarmPoolStatus::Preparing,
                isolation_profile_sha256: isolation_profile_sha256.clone(),
                target_replicas: *target_replicas,
                operator_replicas: Some(*target_replicas),
                active_claims: 0,
                release_seq: seq,
                retire_eligible_after_ms: None,
                last_detached_at_ms: req.now_ms,
                idle_ttl_ms: None,
                op_lease: None,
            },
            image: image.clone(),
            configuration: Some(config.clone()),
            binding: None,
            revision: 1,
            last_op_fence: 0,
            reconcile_requested: true,
            pending_admin_settlement: pending.cloned(),
            observed_ready_replicas: 0,
            observed_spec_replicas: 0,
            last_reconciled_at_ms: None,
            last_error: None,
            created_at_ms: req.now_ms,
            updated_at_ms: req.now_ms,
        };
        self.targets
            .insert_one(encode_target(&row)?)
            .session(tx)
            .await?;
        Ok(Ok((row, disabled)))
    }

    pub(super) async fn admin_lane(
        &self,
        tx: &mut ClientSession,
        lane: WarmPoolLane,
    ) -> Result<LaneRelease, WarmPoolV2StoreError> {
        let row = self
            .lane_releases
            .find_one(doc! {"_id":lane.as_str()})
            .session(tx)
            .await?
            .ok_or(WarmPoolV2StoreError::NotFound)?;
        Ok(decode_lane_release(&row)?.release)
    }

    pub(super) async fn write_selection(
        &self,
        tx: &mut ClientSession,
        lane: &LaneRelease,
        id: &str,
        image: &str,
        replicas: u32,
        now: i64,
    ) -> Result<u64, WarmPoolV2StoreError> {
        let seq = lane
            .next_release_seq()
            .map_err(|_| WarmPoolV2StoreError::Invalid("release_seq"))?;
        let updated = self.lane_releases.update_one(doc!{"_id":lane.lane.as_str(),"release_seq":signed_u64(lane.release_seq,"release_seq")?},
            doc!{"$set":{"active_default_pool_id":id,"active_image":image,"active_operator_replicas":i64::from(replicas),
                "release_seq":signed_u64(seq,"release_seq")?,"candidate":Bson::Null,"updated_at_ms":now}}).session(&mut *tx).await?;
        if updated.matched_count != 1 {
            return Err(WarmPoolV2StoreError::Superseded);
        }
        // A CD worker racing this change must replan from the newly committed size and target.
        if let Some(candidate) = lane
            .candidate
            .as_ref()
            .filter(|candidate| candidate.pool_id != id)
        {
            let raw = self
                .targets
                .find_one(doc! {"_id":&candidate.pool_id})
                .session(&mut *tx)
                .await?
                .ok_or(WarmPoolV2StoreError::NotFound)?;
            self.drain_superseded(tx, &decode_target(&raw)?, now)
                .await?;
        }
        Ok(seq)
    }

    async fn drain_superseded(
        &self,
        tx: &mut ClientSession,
        old: &WarmPoolTargetDoc,
        now: i64,
    ) -> Result<(), WarmPoolV2StoreError> {
        let set = doc! {"status":WarmPoolStatus::Draining.as_str(),"target_replicas":0_i64,
        "retire_eligible_after_ms":now,"updated_at_ms":now};
        match clear_pool_lease_and_advance_fence(&self.targets, tx, old, set, true).await? {
            PreemptionOutcome::Applied { .. } => Ok(()),
            PreemptionOutcome::StaleFence => Err(WarmPoolV2StoreError::StaleFence),
            PreemptionOutcome::Superseded => Err(WarmPoolV2StoreError::Superseded),
        }
    }
    pub(super) async fn admin_inventory_impl(
        &self,
    ) -> Result<(Vec<WarmPoolTargetDoc>, Vec<super::LaneReleaseDoc>), WarmPoolV2StoreError> {
        // Both collections default to majority. Override it on each find so the
        // snapshot session pins the targets and pointers to the same cluster time.
        let mut session = self.client.start_session().snapshot(true).await?;
        let mut lanes = Vec::new();
        let mut cursor = self
            .lane_releases
            .find(doc! {"_id":{"$in":["agent","machine"]}})
            .read_concern(mongodb::options::ReadConcern::snapshot())
            .session(&mut session)
            .await?;
        while let Some(raw) = cursor.next(&mut session).await.transpose()? {
            lanes.push(super::documents::decode_lane_release(&raw)?);
        }
        let mut rows = Vec::new();
        let mut cursor = self
            .targets
            .find(doc! {"status": {"$in":super::NON_RETIRED_STATUSES}})
            .sort(doc! {"lane_machine":1,"release_seq":-1,"_id":1})
            .read_concern(mongodb::options::ReadConcern::snapshot())
            .session(&mut session)
            .await?;
        while let Some(raw) = cursor.next(&mut session).await.transpose()? {
            rows.push(decode_target(&raw)?);
        }
        Ok((rows, lanes))
    }
}
