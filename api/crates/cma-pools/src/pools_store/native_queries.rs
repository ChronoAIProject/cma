//! Named MongoDB reads for the native warm-pool collections.

use cma_kit_mongo::majority_collection;
use cma_service_migrations::warm_pool_v2::{LANE_RELEASES, WARM_POOL_TARGETS_V2};
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    ClientSession, Collection, Cursor, SessionCursor,
};

use super::PoolsStore;
use crate::warm_pool::WarmPoolLane;

impl PoolsStore {
    // formal: no decision — Supply the owned lane collection and database to the majority handle constructor.
    pub(super) fn lane_releases(&self) -> Collection<Document> {
        majority_collection(&self.database, LANE_RELEASES)
    }

    // formal: no decision — Supply the owned target collection and database to the majority handle constructor.
    pub(super) fn native_targets(&self) -> Collection<Document> {
        majority_collection(&self.database, WARM_POOL_TARGETS_V2)
    }

    // formal: blocked — Read a single lane. | mongodb::Collection and BSON | WarmPoolLane::as_str fixes the lane key. | cma store::warm_pools_v2::tests::release_admin_txn_tests::lane_bootstrap_staging_preemption_promotion_and_expiry_work_atomically
    pub async fn native_lane(
        &self,
        lane: WarmPoolLane,
    ) -> mongodb::error::Result<Option<Document>> {
        self.lane_releases()
            .find_one(doc! {"_id": lane.as_str()})
            .await
    }

    // formal: no decision — Forward the supplied pool ID into the exact MongoDB lookup.
    pub async fn native_target(&self, pool_id: &str) -> mongodb::error::Result<Option<Document>> {
        self.native_targets().find_one(doc! {"_id": pool_id}).await
    }

    // formal: no decision — Render the supplied shard IDs as signed BSON and open the cursor in shard and ID order.
    pub async fn native_lanes_for_shards(
        &self,
        shards: &[u16],
    ) -> mongodb::error::Result<Cursor<Document>> {
        self.lane_releases()
            .find(shard_filter(shards))
            .sort(doc! {"shard_id": 1, "_id": 1})
            .await
    }

    // formal: blocked — Read the live targets of the supplied shards. | mongodb::Cursor and BSON | non_retired_pool_statuses fixes the live-state filter. | pools_store::native_queries::tests::native_shard_filters_keep_bson_order_width_and_live_statuses
    pub async fn native_targets_for_shards(
        &self,
        shards: &[u16],
    ) -> mongodb::error::Result<Cursor<Document>> {
        self.native_targets()
            .find(live_target_shard_filter(shards))
            .sort(doc! {"shard_id": 1, "status": 1, "_id": 1})
            .await
    }

    // formal: blocked — Read both authoritative lanes in the supplied snapshot. | mongodb::SessionCursor and BSON | WarmPoolLane::as_str fixes both lane keys. | cma store::warm_pools_v2::tests::release_admin_txn_tests::admin_idempotency_reuses_operation_claims_for_three_state_lifecycle
    pub async fn native_lanes_in_snapshot(
        &self,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<SessionCursor<Document>> {
        self.lane_releases()
            .find(doc! {"_id": {"$in": [WarmPoolLane::Agent.as_str(), WarmPoolLane::Machine.as_str()]}})
            .read_concern(ReadConcern::snapshot())
            .session(session)
            .await
    }

    // formal: blocked — Read live targets in the supplied snapshot. | mongodb::SessionCursor and BSON | non_retired_pool_statuses fixes the live-state filter. | cma store::warm_pools_v2::tests::release_admin_txn_tests::admin_idempotency_reuses_operation_claims_for_three_state_lifecycle
    pub async fn native_targets_in_snapshot(
        &self,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<SessionCursor<Document>> {
        self.native_targets()
            .find(doc! {"status": {"$in": crate::non_retired_pool_statuses()}})
            .sort(doc! {"lane_machine": 1, "release_seq": -1, "_id": 1})
            .read_concern(ReadConcern::snapshot())
            .session(session)
            .await
    }
}

// formal: no decision — Render each supplied shard in the same order as a BSON Int64.
fn shard_filter(shards: &[u16]) -> Document {
    let shard_list: Vec<i64> = shards.iter().copied().map(i64::from).collect();
    doc! {"shard_id": {"$in": shard_list}}
}

// formal: blocked — Encode the supplied shards and live statuses. | mongodb::bson::Document | non_retired_pool_statuses fixes the live-state filter. | pools_store::native_queries::tests::native_shard_filters_keep_bson_order_width_and_live_statuses
fn live_target_shard_filter(shards: &[u16]) -> Document {
    let mut filter = shard_filter(shards);
    filter.insert("status", doc! {"$in": crate::non_retired_pool_statuses()});
    filter
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_shard_filters_keep_bson_order_width_and_live_statuses() {
        let shards = [4, 0, u16::MAX, 4];
        let expected = doc! {"shard_id": {"$in": [4_i64, 0_i64, 65535_i64, 4_i64]}};
        assert_eq!(
            mongodb::bson::serialize_to_vec(&shard_filter(&shards)).unwrap(),
            mongodb::bson::serialize_to_vec(&expected).unwrap(),
        );
        let mut with_status = expected;
        with_status.insert(
            "status",
            doc! {"$in": ["preparing", "active", "draining", "removing"]},
        );
        assert_eq!(
            mongodb::bson::serialize_to_vec(&live_target_shard_filter(&shards)).unwrap(),
            mongodb::bson::serialize_to_vec(&with_status).unwrap(),
        );
    }
}
