//! Typed native lane and target reads for a member's owned shards.

use mongodb::error::Error;
use serde::de::DeserializeOwned;

use super::{
    lane_release_bson::{decode_pool_lane_release, LaneReleaseDoc},
    target_bson::{decode_pool_target, WarmPoolTargetDoc},
    PoolsStore,
};
use crate::{target_scan_should_yield, warm_pool::WarmPoolLane};

/// Read or decode failure for a native lane or target collection.
#[derive(Debug, thiserror::Error)]
pub enum PoolReadError {
    #[error(transparent)]
    Mongo(#[from] Error),
    #[error("invalid pool field {0}")]
    Invalid(&'static str),
}

impl PoolsStore {
    /// Read the release for one named lane.
    // formal: blocked — Read the named lane and return its original optional record. | mongodb::Collection and BSON | native_lane fixes the key and decode_pool_lane_release preserves the input fields and first refusal. | owned_lane_reads_keep_shards_order_and_exact_errors
    pub async fn read_native_lane(
        &self,
        lane: WarmPoolLane,
    ) -> Result<Option<LaneReleaseDoc>, PoolReadError> {
        self.native_lane(lane)
            .await?
            .as_ref()
            .map(|raw| {
                decode_pool_lane_release(raw).map_err(|error| PoolReadError::Invalid(error.0))
            })
            .transpose()
    }

    /// List the lane releases for these shards in their stored order.
    // formal: blocked — Return each lane release for the requested shards or its first invalid field. | mongodb::Cursor and BSON | Empty shards return before querying; native_lanes_for_shards fixes the stored sort and decode_pool_lane_release preserves the original first refusal. | owned_lane_reads_keep_shards_order_and_exact_errors
    pub async fn list_native_lane_releases(
        &self,
        shards: &[u16],
    ) -> Result<Vec<LaneReleaseDoc>, PoolReadError> {
        if shards.is_empty() {
            return Ok(Vec::new());
        }
        let mut cursor = self.native_lanes_for_shards(shards).await?;
        let mut releases = Vec::new();
        while cursor.advance().await? {
            let raw = cursor.deserialize_current()?;
            releases.push(
                decode_pool_lane_release(&raw).map_err(|error| PoolReadError::Invalid(error.0))?,
            );
        }
        Ok(releases)
    }

    /// Read the original target by ID and decode historical fields as before.
    // formal: blocked — Read the named target and return the original optional record. | mongodb::Collection and BSON | native_target fixes the key and decode_pool_target preserves the input fields and first refusal. | owned_target_reads_keep_shards_order_and_exact_errors
    pub async fn read_native_target<Configuration, Binding>(
        &self,
        pool_id: &str,
    ) -> Result<Option<WarmPoolTargetDoc<Configuration, Binding>>, PoolReadError>
    where
        Configuration: DeserializeOwned,
        Binding: DeserializeOwned,
    {
        self.native_target(pool_id)
            .await?
            .as_ref()
            .map(|raw| {
                decode_pool_target(raw).map_err(|error| PoolReadError::Invalid(error.0))
            })
            .transpose()
    }

    /// List the live targets for these shards in the order the reconciler uses.
    // formal: blocked — Return every live target in the requested shards or its first invalid field. | mongodb::Cursor, BSON and tokio::task::yield_now | native_targets_for_shards keeps the sort, and target_scan_should_yield fixes the cadence after decoded rows. | owned_target_reads_keep_shards_order_and_exact_errors
    pub async fn list_native_live_targets<Configuration, Binding>(
        &self,
        shards: &[u16],
    ) -> Result<Vec<WarmPoolTargetDoc<Configuration, Binding>>, PoolReadError>
    where
        Configuration: DeserializeOwned,
        Binding: DeserializeOwned,
    {
        if shards.is_empty() {
            return Ok(Vec::new());
        }
        let mut cursor = self.native_targets_for_shards(shards).await?;
        let mut targets = Vec::new();
        while cursor.advance().await? {
            let raw = cursor.deserialize_current()?;
            targets.push(
                decode_pool_target(&raw).map_err(|error| PoolReadError::Invalid(error.0))?,
            );
            if target_scan_should_yield(targets.len()) {
                tokio::task::yield_now().await;
            }
        }
        Ok(targets)
    }
}
