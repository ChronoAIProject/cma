use super::*;
use crate::store::{
    native_prepared::NativePreparedPlan,
    warm_pools_v2::selection::{self, SelectedPool},
};

impl MongoPreparedBufferPort {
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
        let plan = match &selected {
            Some(pool) if pool.image != image => return Err("prepared lane release changed".into()),
            Some(pool) if pool.replicas > 0 && pool.prepared_slots > 0 => {
                self.plans.for_release(lane, image, pool.capacity)?
            }
            _ => None,
        };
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
    pub(super) async fn sync_plan(
        &self,
        lane: WarmPoolLane,
        image: &str,
        target: usize,
    ) -> Result<(), String> {
        let target = i32::try_from(target).map_err(|error| error.to_string())?;
        let (selected, plan) = self.selected_plan(lane, image).await?;
        let configured = selected
            .as_ref()
            .filter(|pool| pool.replicas > 0)
            .map_or(0, |pool| i32::from(pool.prepared_slots));
        if configured != target {
            return Err("prepared lane target changed".into());
        }
        if target > 0 && plan.is_none() {
            return Err("prepared lane target lacks a plan".into());
        }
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
                    } else {
                        let matched = self.pools.lane_releases.update_one(
                            doc!{"_id":lane.as_str(),"active_default_pool_id":mongodb::bson::Bson::Null, "active_image":image},
                            doc!{"$inc":{"prepared_fence":1_i64}}
                        ).session(&mut *session).await?;
                        if matched.matched_count != 1 { return Err(WarmPoolV2StoreError::Conflict("prepared_selection_changed")); }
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
