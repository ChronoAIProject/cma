//! Read-only pickup. The worker claims the exact row by revision at dispatch.
use super::MongoSandboxStore;
use futures_util::TryStreamExt;
use layer2_core::{
    ids::AgentCommandId,
    sandbox::agent_io::{CommandLedgerError, InterruptPickup, ScheduledAgentCommand},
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
    // formal: blocked — MongoDB reads the exact Agent's live, queued Message for sandbox::live_agents::recovery::wake_rule::connection_retry_wake. | sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::waiting_message_retries_when_retained_connection_hold_ends
    pub(crate) async fn waiting_message_for_connection_retry(
        &self,
        agent_id: &AgentId,
    ) -> Result<bool, CommandLedgerError> {
        // A claim can still be live while the command waits for a receiver.
        // Dispatch evidence, rather than the claim lease, excludes a send.
        let result = self
            .agent_commands
            .find_one(doc! {
                "agent_id": agent_id.as_str(),
                "status": "queued",
                "record.receipt.envelope.command.type": "message",
                "queue_deadline": {"$gt": layer2_core::now_rfc3339(), "$not": {"$type": "array"}},
                "record.work.dispatch": null,
            })
            .projection(doc! {"_id": 1})
            .max_time(crate::worker_supervision::DISCOVERY_DEADLINE)
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        Ok(result.is_some())
    }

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
            .aggregate([
                doc! {"$match":filter},
                doc! {"$sort":{"queue_deadline":1,"_id":1}},
                doc! {"$limit":i64::from(limit)},
                doc! {"$lookup":{
                    "from":self.agent_command_orders.name(),
                    "localField":"agent_id","foreignField":"_id","as":"lane",
                }},
                doc! {"$unwind":{"path":"$lane","preserveNullAndEmptyArrays":true}},
            ])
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
            let agent_id = field("agent_id")?;
            let lane = row
                .get_document("lane")
                .ok()
                .and_then(|lane| super::lane_records::read(lane, &agent_id).ok());
            if items.len() + 1 == usize::from(limit) {
                next = Some((field("queue_deadline")?, id.clone()));
            }
            items.push(ScheduledAgentCommand {
                id: AgentCommandId(id),
                turn_wait_agent: Some(AgentId(agent_id)),
                interrupt: true,
                // A malformed row must not hide later controls. Fall back to
                // the ordinary checked read for that one identity.
                pending_interrupt: super::targeted_control::read_checked_command(self, &row)
                    .await
                    .ok()
                    .zip(lane)
                    .map(|(command, lane)| Box::new(InterruptPickup { command, lane })),
                dispatched: false,
                reconcile_current: false,
                streaming_progress: false,
            });
        }
        Ok((items, next))
    }
}
