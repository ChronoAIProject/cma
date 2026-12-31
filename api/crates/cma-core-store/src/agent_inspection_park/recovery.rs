//! Let the database operator requeue one observed park after a receiver repair.
//! A numbered park names its operation lease; a retained park names its conversation.
use super::*;
use crate::agent_access_requests::worker_rules::exactly_one_match;

impl CoreStore {
    /// The operator's view of the unconfirmed park that this Agent's current custody holds.
    // formal: blocked — Read the reviewed fields of the current park. | MongoDB driver | The driver returns the projected park or none. | agent_inspection_park::recovery_follows_the_progress_of_its_park
    pub async fn inspection_park_review(
        &self,
        agent: &str,
    ) -> mongodb::error::Result<Option<Document>> {
        let row = self
            .agents()
            .find_one(current_claim_park(agent))
            .projection(
                doc! {"_id": 0, format!("{FIELD}.id"): 1, format!("{FIELD}.phase"): 1,
                format!("{FIELD}.reason"): 1, format!("{FIELD}.operation"): 1,
                format!("{FIELD}.fence"): 1, format!("{FIELD}.originating_fence"): 1,
                format!("{FIELD}.connection"): 1,
                format!("{FIELD}.retry"): 1, format!("{FIELD}.retry_claimed"): 1,
                format!("{FIELD}.probe_at"): 1, format!("{FIELD}.epoch"): 1},
            )
            .await?;
        Ok(row.and_then(|row| row.get_document(FIELD).ok().cloned()))
    }

    /// Grant one retry to the exact park that the operator reviewed.
    // formal: core — Set the retry on the current park with this identity and no earlier retry. | MongoDB driver | Update the one matching park and count the changed rows. | agent_access_requests::worker_rules::exactly_one_match
    pub async fn requeue_inspection_park(
        &self,
        agent: &str,
        park_id: &str,
    ) -> mongodb::error::Result<bool> {
        let mut filter = current_claim_park(agent);
        filter.insert(format!("{FIELD}.id"), park_id);
        filter.insert(format!("{FIELD}.retry"), doc! {"$ne": true});
        let result = self
            .agents()
            .update_one(filter, doc! {"$set": {format!("{FIELD}.retry"): true}})
            .await?;
        Ok(exactly_one_match(result.modified_count))
    }
}

// formal: core — Match only an unconfirmed park of the Agent's current operation or conversation. | MongoDB query | Encode the resolved version, types and fences of both custody forms. | agent_inspection_park::rules::hold_query
fn current_claim_park(agent: &str) -> Document {
    let query = hold_query();
    let marker = format!("${FIELD}");
    doc! {
        "_id": agent,
        format!("{FIELD}.version"): query.version,
        format!("{FIELD}.inspection_confirmed"): {"$ne": true},
        "$expr": {"$or": [
            {"$and": [
                {"$eq": [{"$type": "$op_lease.op_id"}, query.text_type]},
                {"$ne": ["$op_lease.op_id", ""]},
                {"$eq": [format!("{marker}.operation"), "$op_lease.op_id"]},
                {"$eq": [{"$type": "$op_lease.op_fence"}, query.fence_type]},
                {"$gt": ["$op_lease.op_fence", query.no_fence]},
                {"$eq": [format!("{marker}.fence"), "$op_lease.op_fence"]},
                {"$eq": [format!("{marker}.originating_fence"),
                    {"$ifNull": ["$op_lease.admitted_fence", "$op_lease.op_fence"]}]},
            ]},
            retained::custody(&marker),
        ]},
    }
}
