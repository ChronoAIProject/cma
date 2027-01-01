//! An operator changes the serving slot directly. The lane, targets and receipt share one transaction.
use super::{
    admin_txns::advanced_fence,
    documents::{
        decode_lane_release, decode_target, encode_target, signed_u64, PendingAdminSettlement,
    },
    lease_ops::clear_pool_lease_and_advance_fence,
    types::{DisabledWarmPool, PoolReadyCount},
    AdminAdmitOutcome, AdminPoolWriteKind, AdminPoolWriteRequest, MongoWarmPoolV2Store,
    WarmPoolTargetDoc, WarmPoolV2StoreError,
};
use cma_pools::{
    claim_cleanup_policy::pool_write_matched,
    operator_write::{
        existing_pool_agrees, replaced_pool_agrees, selected_configuration_agrees,
        selected_size_valid, selection_step, SelectionStep, ServingPool, StoredShape,
    },
    selection::{
        plan_operator_selection, plan_previous_pool, PreviousPoolAction, SelectedPoolShape,
    },
};
use layer2_core::warm_pool::{
    pool_shard_id, LaneRelease, WarmPoolLane, WarmPoolMode, WarmPoolStatus, WarmPoolTarget,
};
use mongodb::{
    bson::{doc, Bson},
    ClientSession,
};

impl MongoWarmPoolV2Store {
    // formal: blocked — Replace the selected pool of a lane in one transaction. | mongodb::ClientSession | cma_pools::operator_write::{selection_step, selected_configuration_agrees, existing_pool_agrees, replaced_pool_agrees} decide in this order, and plan_previous_pool chooses the pool that is switched off. | warm_pools_v2::tests::selectable_pool_tests::replacing_the_enabled_pool_disables_it_and_records_one_selection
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
            image,
            lane,
            target_replicas,
            isolation_profile_sha256,
        } = &req.kind
        else {
            return Err(WarmPoolV2StoreError::Invalid("create selected pool"));
        };
        if !selected_size_valid(image, *target_replicas) {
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
                Some(decode_target(&raw)?)
            }
            None => None,
        };
        let serving = previous.as_ref().map(|row| ServingPool {
            target: &row.target,
            image: &row.image,
        });
        let step = selection_step(*lane, release.active_image.as_deref(), serving, image);
        match step {
            SelectionStep::Ambiguous => return Ok(Err(AdminAdmitOutcome::Ambiguous)),
            SelectionStep::OtherImage => return Ok(Err(AdminAdmitOutcome::RevisionConflict)),
            SelectionStep::FindCustomPool | SelectionStep::Select => {}
        }
        let mut legacy = doc! {"lane_machine":lane.is_machine(),"mode":WarmPoolMode::OperatorCustom.as_str(),
        "status":{"$in":["active","preparing"]},"target_replicas":{"$gt":0_i64}};
        if let Some(active_image) = &release.active_image {
            legacy.insert("image", active_image);
        }
        if matches!(step, SelectionStep::FindCustomPool)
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
        let previous_action = plan_previous_pool(
            previous
                .as_ref()
                .map(|row| (row.target.pool_id.as_str(), row.target.target_replicas)),
            &req.pool_id,
        );
        let config = req
            .configuration
            .as_ref()
            .ok_or(WarmPoolV2StoreError::Invalid("selected configuration"))?;
        let shape = SelectedPoolShape {
            id: &config.config_sha256,
            image: &config.spec.image.uri,
            cpu_millis: config.spec.cpu_millis,
            memory_mib: config.spec.memory_mib,
        };
        if !selected_configuration_agrees(&shape, &req.pool_id, image) {
            return Err(WarmPoolV2StoreError::Invalid(
                "selected configuration identity",
            ));
        }
        let existing = if matches!(previous_action, PreviousPoolAction::Reuse) {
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
        if let Some(row) = &existing {
            let shape = match (&row.configuration, &row.binding) {
                (Some(stored), _) => StoredShape::Configuration {
                    same: stored == config,
                },
                (None, Some(binding)) => StoredShape::Binding {
                    same_digest: binding.config_sha256 == config.config_sha256,
                    same_spec: binding.spec == config.spec,
                    same_policy: binding.pod_policy == config.pod_policy,
                },
                (None, None) => StoredShape::Missing,
            };
            if !existing_pool_agrees(*lane, &row.target, shape) {
                return Ok(Err(AdminAdmitOutcome::RevisionConflict));
            }
        }

        let disabled = if let (Some(old), PreviousPoolAction::Disable { replicas }) =
            (previous.as_ref(), previous_action)
        {
            let (old_spec, hash) = old
                .configuration
                .as_ref()
                .map(|c| (&c.spec, &c.config_sha256))
                .or_else(|| old.binding.as_ref().map(|b| (&b.spec, &b.config_sha256)))
                .ok_or(WarmPoolV2StoreError::Invalid("previous pool configuration"))?;
            if !replaced_pool_agrees(hash, &old_spec.image.uri, &old.target.pool_id, &old.image) {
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
            self.apply_resize_in_session(tx, req, old, replicas, None, None)
                .await?
                .ok_or(WarmPoolV2StoreError::Superseded)?;
            Some(snapshot)
        } else {
            None
        };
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
                .apply_resize_in_session(tx, req, &current, *target_replicas, pending, Some(seq))
                .await?
                .ok_or(WarmPoolV2StoreError::Superseded)?;
            return Ok(Ok((row, disabled)));
        }
        let row = WarmPoolTargetDoc {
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

    // formal: blocked — Publish the selected pool on the read release sequence and drain a staged candidate. | mongodb::ClientSession | cma_pools::selection::plan_operator_selection names the values and the candidate. | warm_pools_v2::tests::selectable_pool_tests::a_selection_past_a_retired_generation_is_not_restaged_by_the_lane
    pub(super) async fn write_selection(
        &self,
        tx: &mut ClientSession,
        lane: &LaneRelease,
        id: &str,
        image: &str,
        replicas: u32,
        now: i64,
    ) -> Result<u64, WarmPoolV2StoreError> {
        let selection = plan_operator_selection(lane, id, image, replicas)
            .map_err(|_| WarmPoolV2StoreError::Invalid("release_seq"))?;
        let updated = self.lane_releases.update_one(doc!{"_id":lane.lane.as_str(),"release_seq":signed_u64(lane.release_seq,"release_seq")?},
            doc!{"$set":{"active_default_pool_id":selection.pool_id,"active_image":selection.image,"active_operator_replicas":i64::from(selection.replicas),
                "release_seq":signed_u64(selection.release_seq,"release_seq")?,"candidate":Bson::Null,"updated_at_ms":now}}).session(&mut *tx).await?;
        if !pool_write_matched(updated.matched_count) {
            return Err(WarmPoolV2StoreError::Superseded);
        }
        // A CD worker racing this change must replan from the newly committed size and target.
        if let Some(candidate) = selection.drain_candidate {
            let raw = self
                .targets
                .find_one(doc! {"_id":candidate})
                .session(&mut *tx)
                .await?
                .ok_or(WarmPoolV2StoreError::NotFound)?;
            self.drain_superseded(tx, &decode_target(&raw)?, now)
                .await?;
        }
        Ok(selection.release_seq)
    }

    // formal: blocked — Write the draining state under the next fence. | mongodb::ClientSession | fixed fields; advanced_fence answers a lost write | warm_pools_v2::tests::selectable_pool_tests::a_new_size_of_the_selected_pool_drains_the_staged_candidate
    async fn drain_superseded(
        &self,
        tx: &mut ClientSession,
        old: &WarmPoolTargetDoc,
        now: i64,
    ) -> Result<(), WarmPoolV2StoreError> {
        let set = doc! {"status":WarmPoolStatus::Draining.as_str(),"target_replicas":0_i64,
        "retire_eligible_after_ms":now,"updated_at_ms":now};
        let outcome = clear_pool_lease_and_advance_fence(&self.targets, tx, old, set, true).await?;
        advanced_fence(outcome).map(|_| ())
    }
    // formal: blocked — Read the lane and target collections in one snapshot, in their existing order. | mongodb::ClientSession and SessionCursor | non_retired_pool_statuses fixes the target states and WarmPoolLane::as_str fixes the lane keys. | store::warm_pools_v2::tests::release_admin_txn_tests::admin_idempotency_reuses_operation_claims_for_three_state_lifecycle
    pub(super) async fn admin_inventory_impl(
        &self,
    ) -> Result<(Vec<WarmPoolTargetDoc>, Vec<super::LaneReleaseDoc>), WarmPoolV2StoreError> {
        // Both collections default to majority. Override it on each find so the
        // snapshot session pins the targets and pointers to the same cluster time.
        let mut session = self.client.start_session().snapshot(true).await?;
        let mut lanes = Vec::new();
        let mut cursor = self.pools.native_lanes_in_snapshot(&mut session).await?;
        while let Some(raw) = cursor.next(&mut session).await.transpose()? {
            lanes.push(super::documents::decode_lane_release(&raw)?);
        }
        let mut rows = Vec::new();
        let mut cursor = self.pools.native_targets_in_snapshot(&mut session).await?;
        while let Some(raw) = cursor.next(&mut session).await.transpose()? {
            rows.push(decode_target(&raw)?);
        }
        Ok((rows, lanes))
    }
}
