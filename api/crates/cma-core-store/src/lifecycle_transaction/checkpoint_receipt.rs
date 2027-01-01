//! Retain the exact child fences written by this checkpoint begin transaction.

use super::checkpoint_receipt_rules::{
    begins_checkpoint_capture, captured_agent_confirmed, captured_child_confirmed,
    receipt_database_matches, written_capture_fence, CapturedRecord,
};
use crate::agent_log_segments::read_format;
use crate::sandbox_storage::agent_records::{lease_column, rules::signed_column};
use crate::sandbox_transactions::ApplyError;
use crate::CoreStore;
use layer2_core::sandbox::store::{workspace_content_matches, SandboxStoreError};
use layer2_core::sandbox::{Agent, Sandbox, Workspace};
use layer2_core::SandboxId;
use mongodb::bson::{doc, Document};
use mongodb::options::ReadConcern;
use mongodb::{ClientSession, Collection};
use std::future::Future;

const CAPTURE_FENCE: &str = "checkpoint_capture_fence";

type Decode<T> = fn(&Document) -> Result<T, SandboxStoreError>;

/// Decoders of the two child rows.
#[derive(Clone, Copy)]
pub struct CheckpointChildRecords {
    pub agent: Decode<Agent>,
    pub workspace: Decode<Workspace>,
}

/// Reads on the exclusive transaction that begins the checkpoint.
pub trait CheckpointBeginReads {
    fn read_row(
        &mut self,
        collection: &Collection<Document>,
        id: &str,
    ) -> impl Future<Output = mongodb::error::Result<Option<Document>>> + Send;

    /// The complete Workspace set of the Sandbox, or an error.
    fn read_workspaces(
        &mut self,
        sandbox: &SandboxId,
    ) -> impl Future<Output = Result<Vec<Workspace>, ApplyError>> + Send;
}

#[derive(Clone)]
struct Child {
    agent: Agent,
    source: Document,
    fence: i64,
}

#[derive(Clone)]
pub struct CheckpointChildren {
    database: String,
    agents: Vec<Child>,
    workspaces: Vec<(Workspace, i64)>,
}

impl CoreStore {
    // formal: blocked — Record each child with the fence that this begin wrote, Agents before Workspaces. | MongoDB driver, BSON and Agent aggregates | Decided by lifecycle_transaction::checkpoint_receipt_rules::begins_checkpoint_capture and lifecycle_transaction::checkpoint_receipt_rules::written_capture_fence. | checkpoint_receipt::a_begin_reads_agents_before_the_workspace_set
    pub async fn capture_checkpoint_children(
        &self,
        records: CheckpointChildRecords,
        reads: &mut impl CheckpointBeginReads,
        current: &Sandbox,
        next: &Sandbox,
        agents: &[Agent],
    ) -> Result<Option<CheckpointChildren>, ApplyError> {
        if !begins_checkpoint_capture(
            current.lifecycle.checkpoint_capture.is_some(),
            next.lifecycle.checkpoint_capture.is_some(),
        ) {
            return Ok(None);
        }
        let collection = self.agents();
        let mut children = Vec::with_capacity(agents.len());
        for agent in agents {
            let row = reads
                .read_row(&collection, agent.id.as_str())
                .await
                .map_err(ApplyError::Driver)?
                .ok_or_else(refused)?;
            if (records.agent)(&row).map_err(ApplyError::Domain)? != *agent {
                return Err(refused());
            }
            let fence = written_capture_fence(stored_fence(&row)).ok_or_else(refused)?;
            children.push(Child {
                agent: agent.clone(),
                source: binding(&row).map_err(ApplyError::Domain)?,
                fence,
            });
        }
        let workspaces = reads.read_workspaces(&current.id).await?;
        let collection = self.workspaces();
        let mut workspace_fences = Vec::with_capacity(workspaces.len());
        for workspace in workspaces {
            let row = reads
                .read_row(&collection, workspace.id.as_str())
                .await
                .map_err(ApplyError::Driver)?
                .ok_or_else(refused)?;
            let fence = written_capture_fence(stored_fence(&row)).ok_or_else(refused)?;
            workspace_fences.push((workspace, fence));
        }
        Ok(Some(CheckpointChildren {
            database: self.agents().namespace().db,
            agents: children,
            workspaces: workspace_fences,
        }))
    }

    /// Whether the snapshot still holds every recorded child under its recorded fence.
    // formal: blocked — Read each recorded child in the caller's snapshot and stop at the first difference. | MongoDB driver, BSON and Agent aggregates | Decided by lifecycle_transaction::checkpoint_receipt_rules::receipt_database_matches, lifecycle_transaction::checkpoint_receipt_rules::captured_agent_confirmed and lifecycle_transaction::checkpoint_receipt_rules::captured_child_confirmed. | unanswered_reads::an_unread_receipt_leaves_the_commit_unknown
    pub async fn checkpoint_children_match(
        &self,
        records: CheckpointChildRecords,
        children: &Option<CheckpointChildren>,
        session: &mut ClientSession,
    ) -> Result<bool, SandboxStoreError> {
        let Some(children) = children else {
            return Ok(true);
        };
        let collection = self.agents();
        if !receipt_database_matches(&children.database, &collection.namespace().db) {
            return Ok(false);
        }
        for child in &children.agents {
            let Some(row) = snapshot_row(&collection, child.agent.id.as_str(), session).await?
            else {
                return Ok(false);
            };
            let confirmed = captured_agent_confirmed(
                &(records.agent)(&row)?,
                CapturedRecord {
                    agent: &child.agent,
                    source: &child.source,
                    fence: child.fence,
                },
                |actual: &Agent, recorded: &Agent| actual == recorded,
                || binding(&row),
                |found: Document, recorded: &Document| found == *recorded,
                stored_fence(&row),
            )?;
            if !confirmed {
                return Ok(false);
            }
        }
        let collection = self.workspaces();
        for (workspace, fence) in &children.workspaces {
            let Some(row) = snapshot_row(&collection, workspace.id.as_str(), session).await? else {
                return Ok(false);
            };
            if !captured_child_confirmed(
                &(records.workspace)(&row)?,
                workspace,
                |actual: &Workspace, recorded: &Workspace| {
                    workspace_content_matches(Some(actual), recorded)
                },
                stored_fence(&row),
                *fence,
            ) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

// formal: no decision — Read one row by ID in the caller's snapshot.
async fn snapshot_row(
    collection: &Collection<Document>,
    id: &str,
    session: &mut ClientSession,
) -> Result<Option<Document>, SandboxStoreError> {
    collection
        .find_one(doc! {"_id": id})
        .read_concern(ReadConcern::snapshot())
        .session(session)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))
}

// formal: core — Read the stored type of the fence, then let only a 64-bit number count. | sandbox_storage::agent_records::rules::signed_column
#[doc(hidden)]
pub fn stored_fence(row: &Document) -> Option<i64> {
    signed_column(lease_column(row, CAPTURE_FENCE))
}

// formal: core — Refuse a malformed log envelope, then keep its four stored fields unchanged. | rules::envelope_mode
fn binding(row: &Document) -> Result<Document, SandboxStoreError> {
    // Reject malformed/unknown envelopes, including partial segmented fields.
    read_format(row)?;
    let mut source = Document::new();
    for field in [
        "document_schema_version",
        "agent_log_format",
        "agent_log_incarnation",
        "agent_log_head_revision",
    ] {
        if let Some(value) = row.get(field) {
            source.insert(field, value.clone());
        }
    }
    Ok(source)
}

// formal: no decision — Construct the existing conflict.
fn refused() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}
