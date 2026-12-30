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

pub type ControlCursor = (String, String);

// formal: no decision — Build the fixed index descriptor for pending Interrupts.
pub fn pending_interrupt_index() -> IndexModel {
    IndexModel::builder()
        .keys(doc! {"queue_deadline": 1, "_id": 1, "agent_id": 1})
        .options(
            IndexOptions::builder()
                .name("agent_command_pending_interrupt".to_owned())
                .partial_filter_expression(
                    doc! {"status":"queued", "record.receipt.envelope.command.type":"interrupt"},
                )
                .build(),
        )
        .build()
}

impl CoreStore {
    // formal: blocked — Stream the bounded pending-Interrupt queue and its lane records. | MongoDB cursor | Keep the exact filters, order, lane join and deadline.
    pub async fn pending_interrupt_rows(
        &self,
        owners: Option<Vec<String>>,
        after: Option<ControlCursor>,
        limit: u16,
        now: &str,
        discovery_deadline: Duration,
    ) -> Result<Cursor<Document>, CommandLedgerError> {
        let mut filter = doc! {
            "status": "queued", "record.receipt.envelope.command.type": "interrupt",
            "_id": {"$type": "string"}, "queue_deadline": {"$gt": now, "$not":{"$type":"array"}},
            "record.work.dispatch": null,
            "$or": [{"record.work.lease": null}, {"record.work.lease.expires_at": {"$lte": now}}],
            "$expr": {"$not": [blocks_discovery()]},
        };
        // Query type predicates also match array elements. A projected identity
        // must itself be a string for both owner-scoped and standalone pickup.
        let mut agent = doc! {"$type":"string", "$not":{"$type":"array"}};
        if let Some(ids) = owners {
            agent.insert("$in", ids);
        }
        filter.insert("agent_id", agent);
        if let Some((deadline, id)) = after {
            filter.insert(
                "$and",
                vec![doc! {"$or": [
                    {"queue_deadline": {"$gt": &deadline}},
                    {"queue_deadline": deadline, "_id": {"$gt": id}}
                ]}],
            );
        }
        self.command_rows()
            .aggregate([
                doc! {"$match":filter},
                doc! {"$sort":{"queue_deadline":1,"_id":1}},
                doc! {"$limit":i64::from(limit)},
                doc! {"$lookup":{
                    "from":AGENT_COMMAND_ORDERS,
                    "localField":"agent_id","foreignField":"_id","as":"lane",
                }},
                doc! {"$unwind":{"path":"$lane","preserveNullAndEmptyArrays":true}},
            ])
            .max_time(discovery_deadline)
            .await
            .map_err(|_| CommandLedgerError::Unavailable)
    }
}
