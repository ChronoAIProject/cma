//! Resolve both resources and image from the same committed lane selection.
use cma_service_migrations::warm_pool_v2::{LANE_RELEASES, WARM_POOL_TARGETS_V2};
use futures_util::TryStreamExt as _;
use layer2_core::warm_pool::{WarmPoolLane, WarmPoolMode, WarmPoolStatus};
use layer3_adapter::SandboxCapacity;
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    ClientSession, Database,
};

use super::{
    documents::{decode_lane_release, decode_target},
    WarmPoolV2StoreError,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SelectedPool {
    pub lane: WarmPoolLane,
    pub id: String,
    pub image: String,
    pub capacity: SandboxCapacity,
    pub replicas: u32,
    release_seq: u64,
}

impl SelectedPool {
    pub(in crate::store) async fn fence_prepared_in(
        &self,
        db: &Database,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool> {
        let updated = db
            .collection::<Document>(LANE_RELEASES)
            .update_one(self.filter(), doc! {"$inc":{"prepared_fence":1_i64}})
            .session(session)
            .await?;
        Ok(updated.matched_count == 1)
    }

    fn filter(&self) -> Document {
        doc! {"_id":self.lane.as_str(),"release_seq":self.release_seq as i64,"active_default_pool_id":&self.id,"active_image":&self.image}
    }
    /// A lifecycle transaction can reuse its capture only while this exact selection is current.
    pub(crate) async fn current_in(
        &self,
        db: &Database,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool> {
        Ok(db
            .collection::<Document>(LANE_RELEASES)
            .find_one(self.filter())
            .projection(doc! {"_id":1})
            .session(session)
            .await?
            .is_some())
    }
}

#[cfg(test)]
impl SelectedPool {
    /// An Agent-lane selection and the lane release row that makes it current.
    pub(crate) fn fixture(image: &str, capacity: SandboxCapacity) -> (Self, Document) {
        let pool = Self {
            lane: WarmPoolLane::Agent,
            id: "pool-fixture".into(),
            image: image.into(),
            capacity,
            replicas: 1,
            release_seq: 1,
        };
        let row = pool.filter();
        (pool, row)
    }
}

impl super::MongoWarmPoolV2Store {
    /// Staging can reference an existing definition without changing its revision.
    /// Write the lane in the target transaction so a competing pointer write conflicts.
    pub(super) async fn fence_activation(
        &self,
        tx: &mut ClientSession,
        target: &layer2_core::warm_pool::WarmPoolTarget,
        expected_selected: Option<bool>,
    ) -> Result<(), WarmPoolV2StoreError> {
        let id = &target.pool_id;
        let selection = match expected_selected {
            Some(true) => id.clone().into(),
            Some(false) if target.operator_replicas == Some(0) && target.target_replicas == 0 => {
                mongodb::bson::Bson::Document(doc! {"$ne": id})
            }
            _ => return Err(WarmPoolV2StoreError::Superseded),
        };
        let filter = doc! {
            "_id": target.lane().as_str(),
            "active_default_pool_id": selection,
            "candidate.pool_id": {"$ne": id},
        };
        let write = self
            .lane_releases
            .update_one(filter, doc! {"$inc": {"prepared_fence": 1_i64}})
            .session(tx)
            .await?;
        if write.matched_count == 0 {
            return Err(WarmPoolV2StoreError::Superseded);
        }
        Ok(())
    }
}

pub(crate) async fn capacity(
    database: Option<&Database>,
    lane: WarmPoolLane,
    bootstrap: SandboxCapacity,
) -> Result<SandboxCapacity, WarmPoolV2StoreError> {
    let selected = match database {
        Some(db) => read(db, lane).await?,
        None => None,
    };
    Ok(selected.map_or(bootstrap, |pool| pool.capacity))
}

pub(crate) async fn read(
    db: &Database,
    lane: WarmPoolLane,
) -> Result<Option<SelectedPool>, WarmPoolV2StoreError> {
    read_in(db, lane, None).await
}

pub(in crate::store) async fn read_in(
    db: &Database,
    lane: WarmPoolLane,
    session: Option<&mut ClientSession>,
) -> Result<Option<SelectedPool>, WarmPoolV2StoreError> {
    let lanes = db.collection::<Document>(LANE_RELEASES);
    let query = lanes.aggregate([
        doc! {"$match":{"_id":lane.as_str()}},
        doc! {"$lookup":{"from": WARM_POOL_TARGETS_V2, "localField":"active_default_pool_id",
        "foreignField":"_id", "as":"selected"}},
    ]);
    let row = match session {
        Some(session) => query
            .session(&mut *session)
            .await?
            .next(session)
            .await
            .transpose()?,
        None => {
            query
                .read_concern(ReadConcern::snapshot())
                .await?
                .try_next()
                .await?
        }
    };
    let Some(row) = row else { return Ok(None) };
    let release = decode_lane_release(&row)?.release;
    let Some(id) = release.active_default_pool_id else {
        return Ok(None);
    };
    let invalid = || WarmPoolV2StoreError::Invalid("lane selected pool configuration");
    let raw = row
        .get_array("selected")
        .ok()
        .and_then(|rows| rows.first())
        .and_then(|value| value.as_document())
        .ok_or_else(invalid)?;
    let target = decode_target(raw)?;
    let (spec, hash) = if let Some(configuration) = &target.configuration {
        (&configuration.spec, &configuration.config_sha256)
    } else if let Some(binding) = &target.binding {
        (&binding.spec, &binding.config_sha256)
    } else {
        return Err(invalid());
    };
    if hash != &id
        || target.target.pool_id != id
        || target.target.mode != WarmPoolMode::LaneDefault
        || target.target.lane() != lane
        || release.active_image.as_deref() != Some(target.image.as_str())
        || spec.image.uri != target.image
        || spec.cpu_millis == 0
        || spec.memory_mib == 0
        || !matches!(
            target.target.status,
            WarmPoolStatus::Preparing | WarmPoolStatus::Active
        )
    {
        return Err(invalid());
    }
    Ok(Some(SelectedPool {
        lane,
        id,
        image: target.image,
        capacity: SandboxCapacity {
            cpu_millis: spec.cpu_millis,
            memory_mib: spec.memory_mib,
        },
        replicas: target.target.target_replicas,
        release_seq: release.release_seq,
    }))
}
