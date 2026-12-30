//! Read bounded resource and command evidence within the caller's control snapshot.

use std::future::Future;

use layer2_core::sandbox::{
    agent_io::{CommandLedgerError, TargetedControlReservation},
    Agent, Sandbox,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

pub mod rules;

use rules::{control_row, lookup, Lookup, Row};

#[derive(Default)]
pub struct TargetRows {
    pub existing: Option<Document>,
    pub response: Option<Document>,
}

#[derive(Debug)]
pub enum ReadError {
    Ledger(CommandLedgerError),
    Driver(mongodb::error::Error),
}

impl From<mongodb::error::Error> for ReadError {
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}

pub struct Collections<'a> {
    pub agents: &'a Collection<Document>,
    pub sandboxes: &'a str,
    pub policies: &'a str,
    pub commands: &'a str,
}

// formal: core — Run the bounded BSON aggregation and decode retained rows in their original order. | command_control_resources::rules::control_row
pub async fn read(
    source: Collections<'_>,
    agent_id: &str,
    target: Option<&TargetedControlReservation>,
    session: &mut ClientSession,
    decode_agent: impl FnOnce(&Document) -> Result<Agent, CommandLedgerError>,
    decode_sandbox: impl FnOnce(&Document) -> Result<Sandbox, CommandLedgerError>,
) -> Result<(Document, Agent, Sandbox, Option<Document>, TargetRows), ReadError> {
    let plan = lookup(target);
    let mut pipeline = vec![
        doc! { "$match": { "_id": agent_id } },
        doc! { "$replaceWith": { "agent": "$$ROOT" } },
        doc! { "$lookup": { "from": source.sandboxes, "localField": "agent.sandbox_id",
        "foreignField": "_id", "pipeline": [{ "$limit": 1 }], "as": "parent" } },
        doc! { "$lookup": { "from": source.policies, "localField": "parent._id",
        "foreignField": "_id", "pipeline": [{ "$limit": 1 }], "as": "policy" } },
    ];
    let mut rows = vec![
        mongodb::bson::Bson::from("$agent"),
        doc! { "$ifNull": [{ "$first": "$parent" }, {}] }.into(),
    ];
    if let Lookup::WithControl(target) = &plan {
        // Keep the bounded command rows separate so a source never has to fit beside its parent.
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
            pipeline.push(doc! { "$lookup": { "from": source.commands,
            "pipeline": [{ "$match": filter }, { "$limit": 1 }], "as": field } });
            rows.push(doc! { "$ifNull": [{ "$first": format!("${field}") }, {}] }.into());
        }
    }
    pipeline.extend([
        doc! { "$project": { "_id": 0, "rows": { "$concatArrays": [rows, "$policy"] } } },
        doc! { "$unwind": "$rows" },
        doc! { "$replaceWith": "$rows" },
    ]);
    let rows = source
        .agents
        .aggregate(pipeline)
        .batch_size(6)
        .session(&mut *session)
        .await?;
    read_rows(
        (rows, session),
        plan,
        |(mut rows, session)| async move {
            let row = rows.next(&mut *session).await.transpose()?;
            Ok(((rows, session), row))
        },
        decode_agent,
        decode_sandbox,
    )
    .await
}

// formal: core — Consume the required Agent and parent before optional command and policy rows. | command_control_resources::rules::control_row
pub async fn read_rows<T, A, P, Cursor, Read>(
    cursor: Cursor,
    plan: Lookup<T>,
    mut next: impl FnMut(Cursor) -> Read,
    decode_agent: impl FnOnce(&Document) -> Result<A, CommandLedgerError>,
    decode_sandbox: impl FnOnce(&Document) -> Result<P, CommandLedgerError>,
) -> Result<(Document, A, P, Option<Document>, TargetRows), ReadError>
where
    Read: Future<Output = mongodb::error::Result<(Cursor, Option<Document>)>>,
{
    let (mut cursor, agent_row) = next(cursor).await?;
    let agent_row = agent_row.ok_or(ReadError::Ledger(CommandLedgerError::NotFound))?;
    let agent = decode_agent(&agent_row).map_err(ReadError::Ledger)?;
    let (after_parent, parent_row) = next(cursor).await?;
    cursor = after_parent;
    let parent = match control_row(parent_row.map(|row| (row.is_empty(), row))) {
        Row::Present(row) => decode_sandbox(&row).map_err(ReadError::Ledger)?,
        Row::Missing | Row::Empty => return Err(ReadError::Ledger(CommandLedgerError::NotFound)),
    };
    let mut commands = TargetRows::default();
    if let Lookup::WithControl(_) = plan {
        for slot in [&mut commands.existing, &mut commands.response] {
            let (after_command, command_row) = next(cursor).await?;
            cursor = after_command;
            match control_row(command_row.map(|row| (row.is_empty(), row))) {
                Row::Present(row) => *slot = Some(row),
                Row::Empty => {}
                Row::Missing => return Err(ReadError::Ledger(CommandLedgerError::Corrupt)),
            }
        }
    }
    let (_, policy) = next(cursor).await?;
    Ok((agent_row, agent, parent, policy, commands))
}
