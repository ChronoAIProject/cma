use layer2_core::ids::AgentId;
use layer2_core::sandbox::{
    agent_io::{CommandLedgerError, TargetedControlReservation},
    Agent, Sandbox,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::ApplyError;
use crate::store::{agents::read_agent, sandbox_mongo::MongoSandboxStore, sandboxes::read_sandbox};

#[derive(Default)]
pub(super) struct TargetRows {
    pub(super) existing: Option<Document>,
    pub(super) response: Option<Document>,
}

/// Read the original rows in the control transaction. Emit them separately so two
/// valid records need not fit in a single BSON result. The caller checks policy
/// after validating the observed resource identity.
pub(super) async fn read(
    store: &MongoSandboxStore,
    agent_id: &AgentId,
    target: Option<&TargetedControlReservation>,
    session: &mut ClientSession,
) -> Result<(Document, Agent, Sandbox, Option<Document>, TargetRows), ApplyError> {
    let mut pipeline = vec![
        doc! { "$match": { "_id": agent_id.as_str() } },
        doc! { "$replaceWith": { "agent": "$$ROOT" } },
        doc! { "$lookup": { "from": store.sandboxes.name(), "localField": "agent.sandbox_id",
        "foreignField": "_id", "pipeline": [{ "$limit": 1 }], "as": "parent" } },
        doc! { "$lookup": { "from": store.resource_policies.name(), "localField": "parent._id",
        "foreignField": "_id", "pipeline": [{ "$limit": 1 }], "as": "policy" } },
    ];
    let mut rows = vec![
        mongodb::bson::Bson::from("$agent"),
        doc! { "$ifNull": [{ "$first": "$parent" }, {}] }.into(),
    ];
    if let Some(target) = target {
        // The two unique command indexes bound the results. Keep the rows
        // separate so a large source never has to fit beside its parent.
        for (field, filter) in [
            (
                "control",
                doc! { "scope": target.command.scope(), "key_sha256": &target.command.key_sha256 },
            ),
            (
                "response",
                doc! { "response_id": target.target.response_id.as_str() },
            ),
        ] {
            pipeline.push(doc! { "$lookup": { "from": store.agent_commands.name(),
            "pipeline": [{ "$match": filter }, { "$limit": 1 }], "as": field } });
            rows.push(doc! { "$ifNull": [{ "$first": format!("${field}") }, {}] }.into());
        }
    }
    pipeline.extend([
        doc! { "$project": { "_id": 0, "rows": { "$concatArrays": [rows, "$policy"] } } },
        doc! { "$unwind": "$rows" },
        doc! { "$replaceWith": "$rows" },
    ]);
    let mut rows = store
        .agents
        .aggregate(pipeline)
        .batch_size(6)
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
    let mut commands = TargetRows::default();
    if target.is_some() {
        for slot in [&mut commands.existing, &mut commands.response] {
            let row = rows
                .next(&mut *session)
                .await
                .transpose()?
                .ok_or(CommandLedgerError::Corrupt)?;
            *slot = (!row.is_empty()).then_some(row);
        }
    }
    let policy = rows.next(&mut *session).await.transpose()?;
    Ok((agent_row, agent, parent, policy, commands))
}
