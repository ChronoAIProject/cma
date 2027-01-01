//! Snapshot reads and same-session write fences for the selected lane target.

use cma_service_migrations::warm_pool_v2::{LANE_RELEASES, WARM_POOL_TARGETS_V2};
use mongodb::{
    bson::{doc, Bson, Document},
    options::ReadConcern,
    ClientSession,
};

use super::{
    selected_lane_policy::{
        lane_activation_write_matched, plan_lane_activation_selection, LaneActivationSelection,
    },
    PoolsStore,
};
use crate::{
    claim_cleanup_policy::pool_write_matched,
    warm_pool::{WarmPoolLane, WarmPoolTarget},
};

/// The lane, release and target identity captured from one selection snapshot.
#[derive(Clone, Copy)]
pub struct SelectedLaneKey<'a> {
    pub lane: WarmPoolLane,
    pub release_seq: i64,
    pub pool_id: &'a str,
    pub image: &'a str,
}

/// Exact MongoDB filter shared by both consumers of a captured selection.
// formal: no decision — Encode the lane and three captured fields in their original BSON widths.
pub fn selected_lane_filter(key: SelectedLaneKey<'_>) -> Document {
    doc! {
        "_id": key.lane.as_str(),
        "release_seq": key.release_seq,
        "active_default_pool_id": key.pool_id,
        "active_image": key.image,
    }
}

impl PoolsStore {
    // formal: blocked — Join the selected pool to its lane row under the requested snapshot. | mongodb::Cursor and ClientSession | WarmPoolLane::as_str names the lane and the existing session or explicit snapshot supplies the read view. | cma warm_pools_v2::tests::selectable_pool_tests::agent_racing_a_selection_captures_one_complete_size_and_image
    pub async fn native_selected_lane(
        &self,
        lane: WarmPoolLane,
        session: Option<&mut ClientSession>,
    ) -> mongodb::error::Result<Option<Document>> {
        let lanes = self.database.collection::<Document>(LANE_RELEASES);
        let query = lanes.aggregate([
            doc! {"$match": {"_id": lane.as_str()}},
            doc! {
                "$lookup": {
                    "from": WARM_POOL_TARGETS_V2,
                    "localField": "active_default_pool_id",
                    "foreignField": "_id",
                    "as": "selected",
                }
            },
        ]);
        match session {
            Some(session) => query
                .session(&mut *session)
                .await?
                .next(session)
                .await
                .transpose(),
            None => {
                let mut cursor = query.read_concern(ReadConcern::snapshot()).await?;
                if cursor.advance().await? {
                    Ok(Some(cursor.deserialize_current()?))
                } else {
                    Ok(None)
                }
            }
        }
    }

    // formal: blocked — Write the fence only while the same lane selection is current. | mongodb::ClientSession and BSON | selected_lane_filter keeps every captured field and pool_write_matched fixes the accepted count. | cma store::warm_pools_v2::tests::release_admin_txn_tests::lane_bootstrap_staging_preemption_promotion_and_expiry_work_atomically
    pub async fn fence_native_selection(
        &self,
        session: &mut ClientSession,
        key: SelectedLaneKey<'_>,
    ) -> mongodb::error::Result<bool> {
        let updated = self
            .database
            .collection::<Document>(LANE_RELEASES)
            .update_one(
                selected_lane_filter(key),
                doc! {"$inc": {"prepared_fence": 1_i64}},
            )
            .session(session)
            .await?;
        Ok(pool_write_matched(updated.matched_count))
    }

    // formal: blocked — Read only the identity of the exact captured selection. | mongodb::ClientSession and BSON | selected_lane_filter preserves the row identity and the driver reports whether it exists. | cma warm_pools_v2::tests::selectable_pool_tests::agent_racing_a_selection_captures_one_complete_size_and_image
    pub async fn native_selection_is_current(
        &self,
        session: &mut ClientSession,
        key: SelectedLaneKey<'_>,
    ) -> mongodb::error::Result<bool> {
        Ok(self
            .database
            .collection::<Document>(LANE_RELEASES)
            .find_one(selected_lane_filter(key))
            .projection(doc! {"_id": 1})
            .session(session)
            .await?
            .is_some())
    }

    // formal: blocked — Fence the lane during activation of a target admitted by the supplied selection observation. | mongodb::ClientSession and BSON | plan_lane_activation_selection chooses the allowed selector and lane_activation_write_matched interprets the write receipt. | cma store::warm_pools_v2::tests::release_admin_txn_tests::the_size_of_an_operator_stays_when_the_default_is_retargeted
    pub async fn fence_native_lane_activation(
        &self,
        session: &mut ClientSession,
        target: &WarmPoolTarget,
        expected_selected: Option<bool>,
    ) -> mongodb::error::Result<bool> {
        let plan = plan_lane_activation_selection(
            expected_selected,
            target.operator_replicas,
            target.target_replicas,
        );
        let Some(filter) = activation_filter(target.lane(), &target.pool_id, plan) else {
            return Ok(false);
        };
        let updated = self
            .lane_releases()
            .update_one(filter, doc! {"$inc": {"prepared_fence": 1_i64}})
            .session(session)
            .await?;
        Ok(lane_activation_write_matched(updated.matched_count))
    }
}

// formal: blocked — Render the authorized selector and exclude the same candidate on both write paths. | mongodb::bson::Document | plan_lane_activation_selection supplies the exact selected, nonselected or refused form. | pools_store::selected_lane::tests::activation_filters_keep_the_candidate_exclusion
fn activation_filter(
    lane: WarmPoolLane,
    pool_id: &str,
    plan: LaneActivationSelection,
) -> Option<Document> {
    let selection = match plan {
        LaneActivationSelection::Selected => Bson::from(pool_id),
        LaneActivationSelection::DisabledOutsideSelection => Bson::Document(doc! {"$ne": pool_id}),
        LaneActivationSelection::Refused => return None,
    };
    Some(doc! {
        "_id": lane.as_str(),
        "active_default_pool_id": selection,
        "candidate.pool_id": {"$ne": pool_id},
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activation_filters_keep_the_candidate_exclusion() {
        let candidate = doc! {"$ne": "pool"};
        assert_eq!(
            activation_filter(
                WarmPoolLane::Agent,
                "pool",
                LaneActivationSelection::Selected
            ),
            Some(
                doc! {"_id": "agent", "active_default_pool_id": "pool", "candidate.pool_id": &candidate}
            ),
        );
        assert_eq!(
            activation_filter(
                WarmPoolLane::Agent,
                "pool",
                LaneActivationSelection::DisabledOutsideSelection,
            ),
            Some(
                doc! {"_id": "agent", "active_default_pool_id": &candidate, "candidate.pool_id": &candidate}
            ),
        );
        assert_eq!(
            activation_filter(
                WarmPoolLane::Agent,
                "pool",
                LaneActivationSelection::Refused
            ),
            None,
        );
    }
}
