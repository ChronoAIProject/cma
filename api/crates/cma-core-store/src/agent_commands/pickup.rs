//! Persistent reads for pending Interrupt commands.

use std::time::Duration;

use layer2_core::sandbox::agent_io::CommandLedgerError;
use mongodb::{
    bson::{doc, Document},
    options::IndexOptions,
    Cursor, IndexModel,
};

use super::reconciliation_filter::blocks_discovery;
use crate::{CoreStore, AGENT_COMMAND_ORDERS};

#[doc(hidden)]
pub mod rules;

pub type ControlCursor = (String, String);

// formal: core — Index the pending Interrupts in deadline order. | MongoDB driver and BSON | Cover only the rows of the rule, with the fixed name and keys. | agent_commands::pickup::rules::pending_interrupts
pub fn pending_interrupt_index() -> IndexModel {
    let pending = rules::pending_interrupts();
    IndexModel::builder()
        .keys(doc! {"queue_deadline": 1, "_id": 1, "agent_id": 1})
        .options(
            IndexOptions::builder()
                .name("agent_command_pending_interrupt".to_owned())
                .partial_filter_expression(
                    doc! {(pending.status.0):pending.status.1, (pending.command.0):pending.command.1},
                )
                .build(),
        )
        .build()
}

impl CoreStore {
    // formal: core — Read the scoped pending Interrupt page with the existing lane join. | MongoDB cursor | Execute the planned aggregation at the caller's deadline. | agent_commands::pickup::rules::plan
    pub async fn pending_interrupt_rows(
        &self,
        owners: Option<Vec<String>>,
        after: Option<ControlCursor>,
        limit: u16,
        now: &str,
        discovery_deadline: Duration,
    ) -> Result<Cursor<Document>, CommandLedgerError> {
        self.command_rows()
            .aggregate(pipeline(owners, after, limit, now))
            .max_time(discovery_deadline)
            .await
            .map_err(|_| CommandLedgerError::Unavailable)
    }
}

// formal: core — Render queue and lease eligibility from the same time and original owner scope. | MongoDB BSON | Encode the typed plan with the original exclusive deadline and ID cursor. | agent_commands::pickup::rules::plan
fn pipeline(
    owners: Option<Vec<String>>,
    after: Option<ControlCursor>,
    limit: u16,
    now: &str,
) -> [Document; 5] {
    let plan = rules::plan(owners, after, limit, now);
    let mut filter = doc! {
        "status": "queued", "record.receipt.envelope.command.type": "interrupt",
        "_id": {"$type": "string"}, "queue_deadline": {"$gt": plan.queue_live_after, "$not":{"$type":"array"}},
        "record.work.dispatch": null,
        "$or": [{"record.work.lease": null}, {"record.work.lease.expires_at": {"$lte": plan.lease_expired_at}}],
        "$expr": {"$not": [blocks_discovery()]},
    };
    // Query type predicates also match array elements. A projected identity
    // must itself be a string for both owner-scoped and standalone pickup.
    let mut agent = doc! {"$type":"string", "$not":{"$type":"array"}};
    if let Some(ids) = plan.owners {
        agent.insert("$in", ids);
    }
    filter.insert("agent_id", agent);
    if let Some((deadline, id)) = plan.after {
        filter.insert(
            "$and",
            vec![doc! {"$or": [
                {"queue_deadline": {"$gt": &deadline}},
                {"queue_deadline": deadline, "_id": {"$gt": id}}
            ]}],
        );
    }
    [
        doc! {"$match":filter},
        doc! {"$sort":{"queue_deadline":1,"_id":1}},
        doc! {"$limit":plan.limit},
        doc! {"$lookup":{
            "from":AGENT_COMMAND_ORDERS,
            "localField":"agent_id","foreignField":"_id","as":"lane",
        }},
        doc! {"$unwind":{"path":"$lane","preserveNullAndEmptyArrays":true}},
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pickup_pipeline_retains_exact_scopes_limits_and_lane_join() {
        let now = "2026-01-01T00:00:00Z";
        let deadline = "2026-01-01T00:00:01Z";
        let query = pipeline(
            Some(vec!["agent-one".into()]),
            Some((deadline.into(), "command-one".into())),
            5,
            now,
        );
        let criteria = query[0].get_document("$match").unwrap();
        assert_eq!(
            criteria.get_document("agent_id").unwrap(),
            &doc! {"$type": "string", "$not": {"$type": "array"}, "$in": ["agent-one"]},
        );
        assert_eq!(
            criteria.get_document("queue_deadline").unwrap(),
            &doc! {"$gt": "2026-01-01T00:00:00Z", "$not": {"$type": "array"}},
        );
        assert_eq!(
            criteria.get("$or"),
            doc! {"$or": [
                {"record.work.lease": null},
                {"record.work.lease.expires_at": {"$lte": "2026-01-01T00:00:00Z"}},
            ]}
            .get("$or"),
        );
        assert_eq!(
            criteria.get("$and"),
            doc! {"$and": [{"$or": [
                {"queue_deadline": {"$gt": "2026-01-01T00:00:01Z"}},
                {"queue_deadline": "2026-01-01T00:00:01Z", "_id": {"$gt": "command-one"}},
            ]}]}
            .get("$and"),
        );
        assert_eq!(
            query[1..],
            [
                doc! {"$sort": {"queue_deadline": 1, "_id": 1}},
                doc! {"$limit": 5_i64},
                doc! {"$lookup": {"from": "agent_command_orders",
                "localField": "agent_id", "foreignField": "_id", "as": "lane"}},
                doc! {"$unwind": {"path": "$lane", "preserveNullAndEmptyArrays": true}},
            ]
        );
        let query = pipeline(None, None, 5, now);
        let criteria = query[0].get_document("$match").unwrap();
        assert_eq!(
            criteria.get_document("agent_id").unwrap(),
            &doc! {"$type": "string", "$not": {"$type": "array"}}
        );
        assert_eq!(criteria.get("$and"), None);
    }
}
