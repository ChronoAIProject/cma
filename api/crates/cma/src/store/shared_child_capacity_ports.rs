//! Application filters and decoders for the transaction-fenced child count.

use cma_usage::shared_child_capacity::{count_children, ChildCapacityError};
use layer2_core::{
    sandbox::{store::SandboxStoreError, AgentStatus},
    SandboxId, WorkspaceId,
};
use mongodb::{
    bson::{doc, Bson},
    ClientSession,
};

use super::sandbox_mongo::MongoSandboxStore;

pub(super) enum CapacityError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

// formal: blocked — Map the exact MongoDB and domain outcomes of the Usage reservation read to the existing store errors. | bounded_collection_live_shared_child_and_over_page_dependencies_are_preserved
fn capacity_error(error: ChildCapacityError<SandboxStoreError>) -> CapacityError {
    match error {
        ChildCapacityError::Domain(error) => CapacityError::Domain(error),
        ChildCapacityError::Driver(error) => CapacityError::Driver(error),
        ChildCapacityError::RetainedReservation => {
            CapacityError::Domain(SandboxStoreError::Unavailable(
                "retained legacy child reservations require migration".into(),
            ))
        }
    }
}

// formal: blocked — Supply the original Workspace BSON queries and decoder to child_capacity_read on the caller's fenced session. | bounded_collection_live_shared_child_and_over_page_dependencies_are_preserved
pub(super) async fn workspaces(
    store: &MongoSandboxStore,
    sandbox_id: &SandboxId,
    session: &mut ClientSession,
) -> Result<u64, CapacityError> {
    let database = store.client.database(&store.sandboxes.namespace().db);
    count_children(
        &store.workspaces,
        doc! {"sandbox_id": sandbox_id.as_str(), "removed_at": Bson::Null},
        &database.collection("bridge_allocations"),
        doc! {"record.placement.target.sandbox_id": sandbox_id.as_str(), "record.placement.kind": "reuse_parent"},
        |row| super::workspaces::read_workspace(row).map(|workspace| workspace.id),
        session,
    )
    .await
    .map_err(capacity_error)
}

// formal: blocked — Supply the original Agent BSON queries and decoder to child_capacity_read on the caller's fenced session. | bounded_collection_live_shared_child_and_over_page_dependencies_are_preserved
pub(super) async fn agents(
    store: &MongoSandboxStore,
    sandbox_id: &SandboxId,
    workspace_id: &WorkspaceId,
    session: &mut ClientSession,
) -> Result<u64, CapacityError> {
    // Restart reserves a Workspace slot before its Agent can accept work.
    let reserved_statuses: Vec<_> = super::agents::LIVE_STATUSES
        .iter()
        .copied()
        .chain([AgentStatus::Restarting.name()])
        .collect();
    let database = store.client.database(&store.sandboxes.namespace().db);
    count_children(
        &store.agents,
        doc! {
            "workspace_id": workspace_id.as_str(),
            "status": {"$in": reserved_statuses},
            "record.deleted_at": {"$exists": false},
        },
        &database.collection("bridge_allocations"),
        doc! {"record.placement.target.sandbox_id": sandbox_id.as_str(), "record.placement.kind": "reuse_parent"},
        |row| super::agents::read_agent(row).map(|agent| agent.id),
        session,
    )
    .await
    .map_err(capacity_error)
}
