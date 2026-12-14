use layer2_core::ids::AgentId;
use layer2_core::sandbox::{agent_io::CommandLedgerError, Agent, Sandbox};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::ApplyError;
use crate::store::{agents::read_agent, sandbox_mongo::MongoSandboxStore, sandboxes::read_sandbox};

/// Read the original rows in the control transaction. Emit them separately so two
/// valid records need not fit in a single BSON result. The caller checks policy
/// after validating the observed resource identity.
pub(super) async fn read(
    store: &MongoSandboxStore,
    agent_id: &AgentId,
    session: &mut ClientSession,
) -> Result<(Document, Agent, Sandbox, Option<Document>), ApplyError> {
    let pipeline = [
        doc! { "$match": { "_id": agent_id.as_str() } },
        doc! { "$replaceWith": { "agent": "$$ROOT" } },
        doc! { "$lookup": { "from": store.sandboxes.name(), "localField": "agent.sandbox_id",
        "foreignField": "_id", "pipeline": [{ "$limit": 1 }], "as": "parent" } },
        doc! { "$lookup": { "from": store.resource_policies.name(), "localField": "parent._id",
        "foreignField": "_id", "pipeline": [{ "$limit": 1 }], "as": "policy" } },
        doc! { "$project": { "_id": 0, "rows": { "$concatArrays": [["$agent", { "$ifNull": [{ "$first": "$parent" }, {}] }], "$policy"] } } },
        doc! { "$unwind": "$rows" },
        doc! { "$replaceWith": "$rows" },
    ];
    let mut rows = store
        .agents
        .aggregate(pipeline)
        .batch_size(4)
        .session(&mut *session)
        .await?;
    let agent_row = rows
        .next(&mut *session)
        .await
        .transpose()?
        .ok_or(CommandLedgerError::NotFound)?;
    let agent = read_agent(&agent_row).map_err(|_| CommandLedgerError::Corrupt)?;
    let parent_row = rows
        .next(&mut *session)
        .await
        .transpose()?
        .ok_or(CommandLedgerError::NotFound)?;
    if parent_row.is_empty() {
        return Err(CommandLedgerError::NotFound.into());
    }
    let parent = read_sandbox(&parent_row).map_err(|_| CommandLedgerError::Corrupt)?;
    let policy = rows.next(&mut *session).await.transpose()?;
    Ok((agent_row, agent, parent, policy))
}
