//! Build and apply the original command cancellation fences in resource order.

use std::future::Future;

use cma_kit_mongo::signed;
use layer2_core::sandbox::agent_io::{AdmittedAgentCommand, CommandLedgerError};
use mongodb::bson::{doc, Bson, Document};

use crate::{
    command_reservation_fence::rules::write_matched,
    targeted_control_fence::{fence_resources, rules::ResourceFence},
};

pub mod rules;

use rules::{agent_update_plan, AgentUpdate};

pub struct Rows<'a> {
    pub agent: &'a str,
    pub agent_revision: u64,
    pub agent_created_at: &'a str,
    pub sandbox: &'a str,
    pub sandbox_revision: u64,
    pub sandbox_created_at: &'a str,
    pub schema_version: i64,
}

#[derive(Debug)]
pub enum WriteError<E> {
    Ledger(CommandLedgerError),
    Driver(E),
}

// formal: core — Build the legacy resource filters and require one acknowledged match per ordered write. | queued_cancellation_fence::rules::agent_update_plan
pub async fn resources<P, E, F>(
    port: P,
    rows: Rows<'_>,
    agent_update: Option<Document>,
    mut write: impl FnMut(P, ResourceFence, Document, Document) -> F,
) -> Result<(), WriteError<E>>
where
    F: Future<Output = Result<(P, u64), E>>,
{
    fence_resources((port, agent_update), |(port, mut pending), resource| {
        let fence = || doc! { "$inc": { "agent_command_admission_fence": 1_i64 } };
        let (id, revision, created_at, version, update) = match resource {
            ResourceFence::Agent => (
                rows.agent,
                rows.agent_revision,
                rows.agent_created_at,
                Bson::Document(doc! { "$in": [1_i64, 2_i64] }),
                match agent_update_plan(pending.take()) {
                    AgentUpdate::Prepared(update) => update,
                    AgentUpdate::AddFence => fence(),
                },
            ),
            ResourceFence::Sandbox => (
                rows.sandbox,
                rows.sandbox_revision,
                rows.sandbox_created_at,
                Bson::Int64(rows.schema_version),
                fence(),
            ),
        };
        let revision = signed(revision, "resource revision")
            .map_err(|_| WriteError::Ledger(CommandLedgerError::Corrupt));
        let next = revision.map(|revision| {
            let filter = doc! {
            "_id": id,
            "document_schema_version": version,
            "revision": revision,
            "record.created_at": created_at,
            };
            write(port, resource, filter, update)
        });
        async move {
            let (port, count) = next?.await.map_err(WriteError::Driver)?;
            if !write_matched(count) {
                return Err(WriteError::Ledger(CommandLedgerError::Conflict));
            }
            Ok((port, pending))
        }
    })
    .await
}

// formal: blocked — mongodb::bson::doc! constructs the original source fence after signed conversion in cma-kit-mongo.
pub fn source_filter(
    response: &AdmittedAgentCommand,
    schema_version: i64,
) -> Result<(Document, Document), CommandLedgerError> {
    let revision = signed(response.revision, "source command revision")
        .map_err(|_| CommandLedgerError::Corrupt)?;
    Ok((
        doc! {
            "_id": response.receipt.envelope.command_id.as_str(),
            "document_schema_version": schema_version,
            "revision": revision,
        },
        doc! {"$inc": {"queued_cancellation_fence": 1_i64}},
    ))
}
