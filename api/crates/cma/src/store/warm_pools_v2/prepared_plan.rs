use super::*;
use crate::store::{
    native_prepared::NativePreparedPlan,
    warm_pools_v2::selection::{self, SelectedPool},
};
use cma_pools::prepared_plan_set::{
    prepared_selected_capacity, validate_prepared_lane_target, PreparedLaneTargetError,
};

impl MongoPreparedBufferPort {
    // formal: blocked — Read the selected lane and configure only the plan for its exact requested image. | MongoDB read and provider plan construction | prepared_selected_capacity preserves the selected capacity, absence and changed-image refusal. | sandbox::worker_tests::native_prepared_cold_am_tests::v2_ready_tests::production_v2_refill_reaches_ready_and_transfers_exact_workspace_and_home
    pub(super) async fn selected_plan(
        &self,
        lane: WarmPoolLane,
        image: &str,
    ) -> Result<(Option<SelectedPool>, Option<NativePreparedPlan>), String> {
        let database = self
            .native_prepared
            .client()
            .database(&self.native_prepared.namespace().db);
        let selected = selection::read(&database, lane)
            .await
            .map_err(|e| e.to_string())?;
        let capacity = prepared_selected_capacity(
            selected.as_ref().map(|pool| (pool.image.as_str(), pool.capacity)),
            image,
        )
        .map_err(|_| "prepared lane release changed")?;
        let plan = capacity
            .map(|capacity| {
                self.plans.for_release(lane, |plan| {
                    plan.for_runtime(image, capacity).map_err(|error| error.to_string())
                })
            })
            .transpose()?
            .flatten();
        Ok((selected, plan))
    }

    pub(super) async fn fence_selected(
        &self,
        pool: &SelectedPool,
        session: &mut mongodb::ClientSession,
    ) -> Result<(), WarmPoolV2StoreError> {
        let database = self
            .native_prepared
            .client()
            .database(&self.native_prepared.namespace().db);
        if !pool.fence_prepared_in(&database, session).await? {
            return Err(WarmPoolV2StoreError::Conflict("prepared_selection_changed"));
        }
        Ok(())
    }
    // formal: blocked — Persist the original plan only after the target, captured release and selected lane agree. | MongoDB BSON and session effects | validate_prepared_lane_target fixes the disabled-lane and missing-plan conditions and refusal order, with the original captured release and lane write fences. | sandbox::worker_tests::native_prepared_cold_am_tests::v2_ready_tests::production_v2_refill_reaches_ready_and_transfers_exact_workspace_and_home
    pub(super) async fn sync_plan(
        &self,
        lane: WarmPoolLane,
        image: &str,
        target: usize,
    ) -> Result<(), String> {
        let target = i32::try_from(target).map_err(|error| error.to_string())?;
        let (selected, plan) = self.selected_plan(lane, image).await?;
        validate_prepared_lane_target(
            target,
            selected.as_ref().map(|pool| pool.replicas),
            plan.is_some(),
        )
        .map_err(|error| match error {
            PreparedLaneTargetError::Disabled => "prepared lane is disabled",
            PreparedLaneTargetError::MissingPlan => "prepared lane target lacks a plan",
        })?;
        let value = mongodb::bson::serialize_to_bson(&plan).map_err(|error| error.to_string())?;
        let id = target_document_id(lane);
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
                let selected = selected.as_ref();
                let release = &release;
                Box::pin(async move {
                    self.reservations
                        .fence_released_admission(release, released_lane, &mut *session)
                        .await
                        .map_err(|_| WarmPoolV2StoreError::Conflict("prepared_release_changed"))?;
                    if let Some(pool) = selected {
                        self.fence_selected(pool, session).await?;
                    }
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
