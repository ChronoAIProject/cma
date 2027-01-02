//! Read operator inventory in a single MongoDB snapshot.

use serde::de::DeserializeOwned;

use super::{
    lane_release_bson::{decode_pool_lane_release, LaneReleaseDoc},
    target_bson::{decode_pool_target, WarmPoolTargetDoc},
    PoolsStore,
};

/// The targets and lane pointers observed at one snapshot time.
pub struct PoolAdminInventory<Configuration, Binding> {
    pub targets: Vec<WarmPoolTargetDoc<Configuration, Binding>>,
    pub lanes: Vec<LaneReleaseDoc>,
}

/// A snapshot session, read or stored record could not be used.
#[derive(Debug, thiserror::Error)]
pub enum PoolAdminInventoryError {
    #[error(transparent)]
    Mongo(#[from] mongodb::error::Error),
    #[error("invalid pool field {0}")]
    Invalid(&'static str),
}

impl PoolsStore {
    /// Read both inventory collections at the time established by the first lane query.
    // formal: blocked — Read lanes first and targets second using one read-only snapshot. | mongodb::ClientSession, SessionCursor and BSON | native_lanes_in_snapshot and native_targets_in_snapshot retain the original query filters and order. The existing codecs return the first invalid field. | admin_inventory_keeps_one_snapshot_and_the_original_query_order
    pub async fn native_admin_inventory<Configuration, Binding>(
        &self,
    ) -> Result<PoolAdminInventory<Configuration, Binding>, PoolAdminInventoryError>
    where
        Configuration: DeserializeOwned,
        Binding: DeserializeOwned,
    {
        let mut session = self
            .database
            .client()
            .start_session()
            .snapshot(true)
            .await?;
        let mut lanes = Vec::new();
        let mut cursor = self.native_lanes_in_snapshot(&mut session).await?;
        while let Some(raw) = cursor.next(&mut session).await.transpose()? {
            let lane = decode_pool_lane_release(&raw)
                .map_err(|error| PoolAdminInventoryError::Invalid(error.0))?;
            lanes.push(lane);
        }

        let mut targets = Vec::new();
        let mut cursor = self.native_targets_in_snapshot(&mut session).await?;
        while let Some(raw) = cursor.next(&mut session).await.transpose()? {
            let target = decode_pool_target(&raw)
                .map_err(|error| PoolAdminInventoryError::Invalid(error.0))?;
            targets.push(target);
        }
        Ok(PoolAdminInventory { targets, lanes })
    }
}
