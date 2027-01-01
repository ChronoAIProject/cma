//! Resolve both resources and image from the same committed lane selection.
use cma_pools::selection::{matches_selected_pool, SelectedPoolShape};
use cma_pools::{PoolsStore, SelectedLaneKey};
use layer2_core::warm_pool::WarmPoolLane;
use layer3_adapter::SandboxCapacity;
#[cfg(test)]
use mongodb::bson::Document;
use mongodb::{ClientSession, Database};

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
    // formal: no decision — Forward the captured lane selection and session.
    pub(in crate::store) async fn fence_prepared_in(
        &self,
        db: &Database,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool> {
        PoolsStore::new(db.clone())
            .fence_native_selection(session, self.key())
            .await
    }

    // formal: no decision — The lane BSON decoder supplies an unsigned value read from Int32 or Int64.
    fn key(&self) -> SelectedLaneKey<'_> {
        SelectedLaneKey {
            lane: self.lane,
            release_seq: self.release_seq as i64,
            pool_id: &self.id,
            image: &self.image,
        }
    }
    /// A lifecycle transaction can reuse its capture only while this exact selection is current.
    // formal: no decision — Forward the same captured lane selection and session.
    pub(crate) async fn current_in(
        &self,
        db: &Database,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool> {
        PoolsStore::new(db.clone())
            .native_selection_is_current(session, self.key())
            .await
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
        let row = cma_pools::selected_lane_filter(pool.key());
        (pool, row)
    }
}

impl super::MongoWarmPoolV2Store {
    /// Staging can reference an existing definition without changing its revision.
    /// Write the lane in the target transaction so a competing pointer write conflicts.
    // formal: blocked — Execute the activation fence in the caller's session and preserve Superseded on a missed write. | mongodb::ClientSession | Pools uses plan_lane_activation_selection and lane_activation_write_matched on the original target and expectation. | store::warm_pools_v2::tests::release_admin_txn_tests::lane_bootstrap_staging_preemption_promotion_and_expiry_work_atomically
    pub(super) async fn fence_activation(
        &self,
        tx: &mut ClientSession,
        target: &layer2_core::warm_pool::WarmPoolTarget,
        expected_selected: Option<bool>,
    ) -> Result<(), WarmPoolV2StoreError> {
        if !self
            .pools
            .fence_native_lane_activation(tx, target, expected_selected)
            .await?
        {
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
    let row = PoolsStore::new(db.clone())
        .native_selected_lane(lane, session)
        .await?;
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
    if !matches_selected_pool(
        lane,
        &id,
        release.active_image.as_deref(),
        &target.target,
        &target.image,
        SelectedPoolShape {
            id: hash,
            image: &spec.image.uri,
            cpu_millis: spec.cpu_millis,
            memory_mib: spec.memory_mib,
        },
    ) {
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
