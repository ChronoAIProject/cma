use std::future::Future;

use layer2_core::ids::AgentId;
use layer2_core::sandbox::{
    agent_io::{CommandLedgerError, TargetedControlReservation},
    Agent, Sandbox,
};
use mongodb::{
    bson::{doc, Document},
    options::{AggregateOptions, ReadConcern},
    ClientSession, Collection, SessionCursor,
};

use crate::agent_commands::ApplyError;

#[doc(hidden)]
pub mod rules;

use rules::{command_row, lookups, required_row, Lookup, Resource};

#[derive(Default)]
pub struct TargetRows {
    pub existing: Option<Document>,
    pub response: Option<Document>,
}

pub struct Collections<'a> {
    pub agents: &'a Collection<Document>,
    pub sandboxes: &'a str,
    pub policies: &'a str,
    pub commands: &'a str,
}

struct TargetIdentity<'a> {
    scope: String,
    key_sha256: &'a str,
    response_id: &'a str,
}

/// Read the original rows in the caller's control snapshot. Emit them separately so two
/// valid records need not fit in a single BSON result. The caller checks policy
/// after validating the observed resource identity.
// formal: core — Run the ordered lookup pipeline and stream the original snapshot. | command_control_resources::rules::lookups
pub async fn read(
    source: Collections<'_>,
    agent_id: &AgentId,
    target: Option<&TargetedControlReservation>,
    session: &mut ClientSession,
    standalone_snapshot: bool,
    read_agent: impl FnOnce(&Document) -> Result<Agent, CommandLedgerError>,
    read_sandbox: impl FnOnce(&Document) -> Result<Sandbox, CommandLedgerError>,
) -> Result<Snapshot<Agent, Sandbox>, ApplyError> {
    let target = target.map(|request| TargetIdentity {
        scope: request.command.scope(),
        key_sha256: &request.command.key_sha256,
        response_id: request.target.response_id.as_str(),
    });
    let (pipeline, targeted) = snapshot_pipeline(
        agent_id.as_str(),
        source.sandboxes,
        source.policies,
        source.commands,
        target,
    );
    let cursor = source
        .agents
        .aggregate(pipeline)
        .with_options(
            AggregateOptions::builder()
                .read_concern(standalone_snapshot.then(ReadConcern::snapshot))
                .build(),
        )
        .batch_size(6)
        .session(&mut *session)
        .await?;
    read_rows(
        targeted,
        TransactionRows { cursor, session },
        read_agent,
        read_sandbox,
    )
    .await
}

// formal: core — Encode the planned joins in their retained order with one row per slot. | MongoDB BSON | Apply the plan aliases to the unchanged unique-key and response filters. | command_control_resources::rules::lookups
fn snapshot_pipeline(
    agent_id: &str,
    sandboxes: &str,
    policies: &str,
    commands: &str,
    target: Option<TargetIdentity<'_>>,
) -> (Vec<Document>, bool) {
    let plan = lookups(target);
    let targeted = matches!(plan, Lookup::Targeted { .. });
    let mut pipeline = vec![
        doc! { "$match": { "_id": agent_id } },
        doc! { "$replaceWith": { "agent": "$$ROOT" } },
        doc! { "$lookup": { "from": sandboxes, "localField": "agent.sandbox_id",
        "foreignField": "_id", "pipeline": [{ "$limit": 1 }], "as": "parent" } },
        doc! { "$lookup": { "from": policies, "localField": "parent._id",
        "foreignField": "_id", "pipeline": [{ "$limit": 1 }], "as": "policy" } },
    ];
    let mut rows = vec![
        mongodb::bson::Bson::from("$agent"),
        doc! { "$ifNull": [{ "$first": "$parent" }, {}] }.into(),
    ];
    if let Lookup::Targeted { target, aliases } = plan {
        // The two unique command indexes bound the results. Keep the rows
        // separate so a large source never has to fit beside its parent.
        let filters = [
            doc! { "scope": target.scope, "key_sha256": target.key_sha256 },
            doc! { "response_id": target.response_id },
        ];
        for (field, filter) in aliases.into_iter().zip(filters) {
            pipeline.push(doc! { "$lookup": { "from": commands,
            "pipeline": [{ "$match": filter }, { "$limit": 1 }], "as": field } });
            rows.push(doc! { "$ifNull": [{ "$first": format!("${field}") }, {}] }.into());
        }
    }
    pipeline.extend([
        doc! { "$project": { "_id": 0, "rows": { "$concatArrays": [rows, "$policy"] } } },
        doc! { "$unwind": "$rows" },
        doc! { "$replaceWith": "$rows" },
    ]);
    (pipeline, targeted)
}

/// A source of documents from the caller's control snapshot.
#[doc(hidden)]
pub trait SnapshotRows {
    fn next(
        &mut self,
    ) -> impl Future<Output = mongodb::error::Result<Option<Document>>> + Send + '_;
}

struct TransactionRows<'a> {
    cursor: SessionCursor<Document>,
    session: &'a mut ClientSession,
}

impl SnapshotRows for TransactionRows<'_> {
    // formal: no decision — Advance the original driver cursor on its caller-owned session.
    async fn next(&mut self) -> mongodb::error::Result<Option<Document>> {
        self.cursor.next(&mut *self.session).await.transpose()
    }
}

type Snapshot<A, P> = (Document, A, P, Option<Document>, TargetRows);

#[doc(hidden)]
// formal: core — Decode the Agent and parent before the command rows and policy. | MongoDB cursor | Apply command_row to control then response after both resource decoders succeed. | command_control_resources::rules::required_row
pub async fn read_rows<A, P>(
    targeted: bool,
    mut rows: impl SnapshotRows,
    read_agent: impl FnOnce(&Document) -> Result<A, CommandLedgerError>,
    read_sandbox: impl FnOnce(&Document) -> Result<P, CommandLedgerError>,
) -> Result<Snapshot<A, P>, ApplyError> {
    let agent_row = required_row(Resource::Agent, observe_row(rows.next().await?))
        .ok_or(CommandLedgerError::NotFound)?;
    let agent = read_agent(&agent_row)?;
    let parent_row = required_row(Resource::Parent, observe_row(rows.next().await?))
        .ok_or(CommandLedgerError::NotFound)?;
    let parent = read_sandbox(&parent_row)?;
    let mut commands = TargetRows::default();
    if targeted {
        commands.existing = command_row(observe_row(rows.next().await?))
            .map_err(|_| CommandLedgerError::Corrupt)?;
        commands.response = command_row(observe_row(rows.next().await?))
            .map_err(|_| CommandLedgerError::Corrupt)?;
    }
    let policy = rows.next().await?;
    Ok((agent_row, agent, parent, policy, commands))
}

// formal: no decision — Carry the BSON document and its driver-provided empty flag.
fn observe_row(row: Option<Document>) -> Option<(bool, Document)> {
    row.map(|row| (row.is_empty(), row))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_snapshot_retains_the_exact_aggregation() {
        let target = TargetIdentity {
            scope: "owner:example".into(),
            key_sha256: "example-key",
            response_id: "example-response",
        };
        let (targeted, targeted_reads) = snapshot_pipeline(
            "agent-one",
            "sandboxes",
            "policies",
            "commands",
            Some(target),
        );
        let (plain, plain_reads) =
            snapshot_pipeline("agent-one", "sandboxes", "policies", "commands", None);
        let base = [
            doc! { "$match": { "_id": "agent-one" } },
            doc! { "$replaceWith": { "agent": "$$ROOT" } },
            doc! { "$lookup": { "from": "sandboxes", "localField": "agent.sandbox_id",
            "foreignField": "_id", "pipeline": [{ "$limit": 1 }], "as": "parent" } },
            doc! { "$lookup": { "from": "policies", "localField": "parent._id",
            "foreignField": "_id", "pipeline": [{ "$limit": 1 }], "as": "policy" } },
        ];
        assert!(targeted_reads);
        assert_eq!(targeted[..4], base);
        assert_eq!(
            targeted[4..],
            [
                doc! { "$lookup": { "from": "commands",
                "pipeline": [{ "$match": { "scope": "owner:example", "key_sha256": "example-key" } },
                    { "$limit": 1 }], "as": "control" } },
                doc! { "$lookup": { "from": "commands",
                "pipeline": [{ "$match": { "response_id": "example-response" } },
                    { "$limit": 1 }], "as": "response" } },
                doc! { "$project": { "_id": 0, "rows": { "$concatArrays": [[
                    "$agent",
                    { "$ifNull": [{ "$first": "$parent" }, {}] },
                    { "$ifNull": [{ "$first": "$control" }, {}] },
                    { "$ifNull": [{ "$first": "$response" }, {}] },
                ], "$policy"] } } },
                doc! { "$unwind": "$rows" },
                doc! { "$replaceWith": "$rows" },
            ]
        );
        assert!(!plain_reads);
        assert_eq!(plain[..4], base);
        assert_eq!(
            plain[4..],
            [
                doc! { "$project": { "_id": 0, "rows": { "$concatArrays": [[
                    "$agent", { "$ifNull": [{ "$first": "$parent" }, {}] },
                ], "$policy"] } } },
                doc! { "$unwind": "$rows" },
                doc! { "$replaceWith": "$rows" },
            ]
        );
    }
}
