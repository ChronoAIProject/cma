//! Read-only pickup. The worker claims the exact row by revision at dispatch.
use std::{future::Future, time::Duration};

use futures_util::TryStreamExt;
use layer2_core::{
    ids::AgentCommandId,
    sandbox::agent_io::{
        AdmittedAgentCommand, CommandLedgerError, InterruptPickup, ScheduledAgentCommand,
    },
    AgentId,
};
use mongodb::{
    bson::{doc, Document},
    Collection,
};

pub mod rules;

use rules::{closes_page, evidence, has_candidates};

// formal: blocked — mongodb::IndexModel builds the retained partial scan index.
pub fn pending_interrupt_index() -> mongodb::IndexModel {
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

pub type ControlCursor = (String, String);

pub struct PickupQuery {
    pub owners: Option<Vec<String>>,
    pub after: Option<ControlCursor>,
    pub limit: u16,
    pub deadline: Duration,
}

pub struct PickupSource<'a> {
    pub commands: &'a Collection<Document>,
    pub lane_collection: &'a str,
    pub schema_version: i64,
}

// formal: core — Preserve explicit empty owner scope and the retained pickup bounds. | command_interrupt_pickup::rules::has_candidates
pub async fn pending_interrupts<F: Future<Output = Option<AdmittedAgentCommand>>>(
    source: PickupSource<'_>,
    query: PickupQuery,
    clock: impl FnOnce() -> String,
    blocked: impl FnOnce() -> Document,
    checked: impl FnMut(Document) -> F,
) -> Result<(Vec<ScheduledAgentCommand>, Option<ControlCursor>), CommandLedgerError> {
    let PickupQuery {
        owners,
        after,
        limit,
        deadline,
    } = query;
    if !has_candidates(owners.as_ref().map(Vec::len)) {
        return Ok((Vec::new(), None));
    }
    let now = clock();
    let mut filter = doc! {
        "status": "queued", "record.receipt.envelope.command.type": "interrupt",
        "_id": {"$type": "string"}, "queue_deadline": {"$gt": &now, "$not":{"$type":"array"}},
        "record.work.dispatch": null,
        "$or": [{"record.work.lease": null}, {"record.work.lease.expires_at": {"$lte": &now}}],
        "$expr": {"$not": [blocked()]},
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
    let rows = source
        .commands
        .aggregate([
            doc! {"$match":filter},
            doc! {"$sort":{"queue_deadline":1,"_id":1}},
            doc! {"$limit":i64::from(limit)},
            doc! {"$lookup":{
                "from":source.lane_collection,
                "localField":"agent_id","foreignField":"_id","as":"lane",
            }},
            doc! {"$unwind":{"path":"$lane","preserveNullAndEmptyArrays":true}},
        ])
        .max_time(deadline)
        .await
        .map_err(|_| CommandLedgerError::Unavailable)?;
    project_rows(
        rows,
        limit,
        source.schema_version,
        |mut rows| async move {
            let row = rows
                .try_next()
                .await
                .map_err(|_| CommandLedgerError::Unavailable)?;
            Ok((rows, row))
        },
        checked,
    )
    .await
}

// formal: core — Preserve row order, the page coordinate and fallback identities when either proof is absent. | command_interrupt_pickup::rules::closes_page | command_interrupt_pickup::rules::evidence
pub async fn project_rows<P, Read, Check>(
    mut port: P,
    limit: u16,
    schema_version: i64,
    mut next_row: impl FnMut(P) -> Read,
    mut checked: impl FnMut(Document) -> Check,
) -> Result<(Vec<ScheduledAgentCommand>, Option<ControlCursor>), CommandLedgerError>
where
    Read: Future<Output = Result<(P, Option<Document>), CommandLedgerError>>,
    Check: Future<Output = Option<AdmittedAgentCommand>>,
{
    let mut items = Vec::new();
    let mut next = None;
    loop {
        let (next_port, row) = next_row(port).await?;
        port = next_port;
        let Some(row) = row else { break };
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
            .and_then(|lane| crate::command_lane::read(lane, &agent_id, schema_version).ok());
        if closes_page(items.len(), limit) {
            next = Some((field("queue_deadline")?, id.clone()));
        }
        items.push(ScheduledAgentCommand {
            id: AgentCommandId(id),
            turn_wait_agent: Some(AgentId(agent_id)),
            interrupt: true,
            // A malformed row must not hide later controls. Fall back to
            // the ordinary checked read for that one identity.
            pending_interrupt: evidence(checked(row).await, lane)
                .map(|(command, lane)| Box::new(InterruptPickup { command, lane })),
            dispatched: false,
            reconcile_current: false,
            streaming_progress: false,
        });
    }
    Ok((items, next))
}
