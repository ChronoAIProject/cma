//! Read-only pickup; execution re-reads and claims the exact durable command.
use super::MongoSandboxStore;
use futures_util::TryStreamExt;
use layer2_core::{
    ids::AgentCommandId,
    sandbox::agent_io::{CommandLedgerError, ScheduledAgentCommand},
    AgentId,
};
use mongodb::bson::doc;

pub(in crate::store) fn pending_interrupt_index() -> mongodb::IndexModel {
    mongodb::IndexModel::builder()
        .keys(doc! {"queue_deadline": 1, "_id": 1, "agent_id": 1})
        .options(
            mongodb::options::IndexOptions::builder()
                .name("agent_command_pending_interrupt".to_owned())
                .partial_filter_expression(
                    doc! {"status":"queued", "record.receipt.envelope.command.type":"interrupt"},
                )
                .build(),
        )
        .build()
}

pub(crate) type ControlCursor = (String, String);

impl MongoSandboxStore {
    pub(crate) async fn pending_interrupts(
        &self,
        owners: Option<Vec<String>>,
        after: Option<ControlCursor>,
        limit: u16,
    ) -> Result<(Vec<ScheduledAgentCommand>, Option<ControlCursor>), CommandLedgerError> {
        if owners.as_ref().is_some_and(Vec::is_empty) {
            return Ok((Vec::new(), None));
        }
        let now = layer2_core::now_rfc3339();
        let mut filter = doc! {
            "status": "queued", "record.receipt.envelope.command.type": "interrupt",
            "_id": {"$type": "string"}, "queue_deadline": {"$gt": &now, "$not":{"$type":"array"}},
            "record.work.dispatch": null,
            "$or": [{"record.work.lease": null}, {"record.work.lease.expires_at": {"$lte": &now}}],
            "$expr": {"$not": [super::reconcile_park::blocks_discovery()]},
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
        let mut rows = self
            .agent_commands
            .find(filter)
            .sort(doc! {"queue_deadline": 1, "_id": 1})
            .projection(doc! {"_id": 1, "agent_id": 1, "queue_deadline": 1})
            .limit(i64::from(limit))
            .max_time(crate::worker_supervision::DISCOVERY_DEADLINE)
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        let mut items = Vec::new();
        let mut next = None;
        while let Some(row) = rows
            .try_next()
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?
        {
            let field = |key| {
                row.get_str(key)
                    .map(str::to_owned)
                    .map_err(|_| CommandLedgerError::Corrupt)
            };
            let id = field("_id")?;
            if items.len() + 1 == usize::from(limit) {
                next = Some((field("queue_deadline")?, id.clone()));
            }
            items.push(ScheduledAgentCommand {
                id: AgentCommandId(id),
                turn_wait_agent: Some(AgentId(field("agent_id")?)),
                interrupt: true,
                dispatched: false,
                reconcile_current: false,
            });
        }
        Ok((items, next))
    }
}
