//! Check the numbered custody of a Workspace operation and settle its removal.

use futures_util::future::BoxFuture;
use layer2_core::agent_ownership::ScopedCandidate;
use layer2_core::profiles::validate_workspace_name;
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    store::SandboxStoreError,
    SandboxEventKind, Workspace, WorkspaceStatus,
};
use layer2_core::{SandboxId, WorkspaceId};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};

use crate::sandbox_storage::signed;
use crate::work_claim_authority::workspace_claim;
use crate::work_schema::envelope::rules::names_kind_and_phase;
use crate::workspace_admission_retry::ApplyError;
use crate::workspace_directory_tombstones::{removal_tombstones, IncarnationPath, TombstoneParent};
use crate::workspace_numbered_renewal::live_workspace_operation_claim;
use crate::workspace_removal_children::RemovalChildren;
use crate::workspaces::{read_workspace, workspace_replacement_fields};
use crate::CoreStore;

pub mod rules;
use rules::{
    directory_is_admitted, initial_lease_end, lease_is_the_acquired_one,
    offline_removal_can_settle, operation_can_be_claimed, removal_can_settle,
    stored_lease_is_valid, NumberedLease, OfflineRemoval,
};

// formal: core — Name the Workspace of an operation that a worker may claim. | MongoDB driver and BSON Document | The Workspace aggregate names the operation of its status and an untouched preparation. | workspace_operation_custody::rules::operation_can_be_claimed
pub async fn admitted_candidate(
    store: &CoreStore,
    id: &WorkspaceId,
) -> Result<Option<ScopedCandidate<Workspace>>, SandboxStoreError> {
    let row = store
        .workspace_rows()
        .find_one(doc! {"_id": id.as_str()})
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    let Some(row) = row else {
        return Ok(None);
    };
    let workspace = read_workspace(&row)?;
    let Some(kind) = workspace.operation_kind() else {
        return Ok(None);
    };
    let lease = workspace_operation_lease(row.get("op_lease"), kind)?;
    if !operation_can_be_claimed(lease.map(|_| ()), workspace.is_unclaimed_initial_prepare()) {
        return Ok(None);
    }
    Ok(Some(ScopedCandidate {
        shard_id: layer2_core::sandbox_shard_id(workspace.sandbox_id.as_str()),
        sandbox_id: workspace.sandbox_id.clone(),
        id: workspace,
        placement_revision: 0,
    }))
}

// formal: no decision — Borrow the five compared fields. ActiveOpLease::originating_fence selects the first fence.
fn numbered(lease: &ActiveOpLease) -> NumberedLease<'_> {
    NumberedLease {
        operation: &lease.op_id,
        kind: lease.op_kind,
        owner: &lease.owner_member,
        fence: lease.op_fence,
        origin: lease.originating_fence(),
    }
}

/// Validate present numbered Workspace custody before routing or orphan deferral.
// formal: core — Accept a stored lease only in its exact shape and for the expected operation. | BSON Document and Serde | A missing field is no lease. Every other broken shape is corrupt. Also decided by work_schema::envelope::rules::names_kind_and_phase. | workspace_operation_custody::rules::stored_lease_is_valid
pub fn workspace_operation_lease(
    raw: Option<&Bson>,
    expected_kind: MajorOpKind,
) -> Result<Option<&Document>, SandboxStoreError> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let corrupt = || SandboxStoreError::Corrupt("invalid Workspace operation lease".into());
    let lease = raw.as_document().ok_or_else(corrupt)?;
    if !names_kind_and_phase(
        matches!(lease.get("op_kind"), Some(Bson::String(_))),
        matches!(lease.get("phase"), Some(Bson::String(_))),
    ) {
        return Err(corrupt());
    }
    let active: ActiveOpLease =
        mongodb::bson::deserialize_from_document(lease.clone()).map_err(|_| corrupt())?;
    if !stored_lease_is_valid(numbered(&active), expected_kind) {
        return Err(corrupt());
    }
    Ok(Some(lease))
}

// formal: core — Read the live lease of the claimed Workspace and compare it with the acquired one. | MongoDB driver and BSON Document | The filter binds the claim, the revision and the live operation claim. Also decided by cma_kit_mongo::integer::signed_value. | workspace_operation_custody::rules::lease_is_the_acquired_one
pub async fn workspace_operation(
    store: &CoreStore,
    workspace: &Workspace,
) -> Result<(ActiveOpLease, u64), SandboxStoreError> {
    let acquired = workspace
        .operation_lease()
        .ok_or(SandboxStoreError::Conflict)?;
    let work = workspace_claim(workspace)?;
    let row = store.workspace_rows().find_one(doc! {"$and": [
        work,
        {
            "revision": signed(workspace.revision, "Workspace claim revision").map_err(SandboxStoreError::Corrupt)?,
            "$expr": live_workspace_operation_claim(),
        },
    ]})
        .projection(doc! {"op_lease": 1})
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        .ok_or(SandboxStoreError::Conflict)?;
    let lease = row
        .get_document("op_lease")
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let active: ActiveOpLease = mongodb::bson::deserialize_from_document(lease.clone())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let originating_fence = active.originating_fence();
    if !lease_is_the_acquired_one(numbered(&active), numbered(acquired)) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok((active, originating_fence))
}

/// The three writes of a settled removal that the application lends.
pub trait SettlementPort: Sync {
    /// Remember the directories that the next start of the Sandbox deletes.
    fn append_tombstones<'a>(
        &'a self,
        session: &'a mut ClientSession,
        parent: &'a TombstoneParent<'_>,
        paths: &'a [IncarnationPath],
    ) -> BoxFuture<'a, Result<(), ApplyError>>;
    /// Replace the row that is still being removed under this fence.
    fn write_removed<'a>(
        &'a self,
        session: &'a mut ClientSession,
        id: &'a str,
        fence: u64,
        fields: Document,
    ) -> BoxFuture<'a, Result<(), ApplyError>>;
    fn append_event<'a>(
        &'a self,
        session: &'a mut ClientSession,
        sandbox: &'a SandboxId,
        at: String,
        kind: SandboxEventKind,
    ) -> BoxFuture<'a, Result<(), ApplyError>>;
}

// formal: core — Remember the directories of a removal under a Paused Sandbox, then settle it. | MongoDB session | layer2_core::profiles::validate_workspace_name checks the name. Also decided by workspace_operation_custody::rules::removal_can_settle, workspace_operation_custody::rules::directory_is_admitted. | workspace_operation_custody::rules::offline_removal_can_settle
pub async fn settle_paused_workspace_removal<P: SettlementPort>(
    tx: &mut ClientSession,
    port: &P,
    workspace: Workspace,
    lease: &ActiveOpLease,
    parent: &TombstoneParent<'_>,
    children: &RemovalChildren,
    at: &str,
) -> Result<Workspace, ApplyError> {
    let removal = OfflineRemoval {
        parent: parent.sandbox.id.as_str(),
        parent_owner: parent.sandbox.owner.as_str(),
        parent_status: parent.sandbox.status,
        parent_runtime: parent
            .sandbox
            .runtime
            .as_ref()
            .map(|runtime| runtime.runtime_id.as_str()),
        sandbox: workspace.sandbox_id.as_str(),
        owner: workspace.owner.as_str(),
    };
    if !offline_removal_can_settle(removal) || !removal_can_settle(workspace.status, lease.op_kind)
    {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    if !directory_is_admitted(
        validate_workspace_name(&workspace.name).is_ok(),
        &workspace.path,
        &format!("/home/cma/{}", workspace.name),
    ) {
        return Err(ApplyError::Domain(SandboxStoreError::Corrupt(
            "Workspace directory does not match its admitted name".into(),
        )));
    }
    let paths = removal_tombstones(&workspace, &children.agents, children.worktrees.values())?;
    port.append_tombstones(tx, parent, &paths).await?;
    settle_workspace_removal(tx, port, workspace, lease, at).await
}

// formal: core — Write the Removed Workspace under its lease and append its event. | MongoDB session and Workspace aggregate | The aggregate checks the transition, and the port refuses a row whose fence or status changed. | workspace_operation_custody::rules::removal_can_settle
pub async fn settle_workspace_removal<P: SettlementPort>(
    tx: &mut ClientSession,
    port: &P,
    mut workspace: Workspace,
    lease: &ActiveOpLease,
    at: &str,
) -> Result<Workspace, ApplyError> {
    if !removal_can_settle(workspace.status, lease.op_kind) {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    workspace.work.reset_schedule(at.to_owned());
    workspace
        .transition(WorkspaceStatus::Removed, at.to_owned(), None)
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    let fields = workspace_replacement_fields(&workspace).map_err(ApplyError::Domain)?;
    port.write_removed(tx, workspace.id.as_str(), lease.op_fence, fields)
        .await?;
    port.append_event(
        tx,
        &workspace.sandbox_id,
        at.to_owned(),
        SandboxEventKind::WorkspaceRemoved {
            workspace_id: workspace.id.clone(),
        },
    )
    .await?;
    Ok(workspace)
}

// formal: core — Name the first operation, parse its admission time and leave its custody open. | BSON DateTime | Pass on a time that cannot be read. ActiveOpLease::successor numbers the lease. | workspace_operation_custody::rules::initial_lease_end
pub fn initial_workspace_lease(
    workspace: &Workspace,
    at: &str,
) -> Result<ActiveOpLease, ApplyError> {
    let admitted_at = mongodb::bson::DateTime::parse_rfc3339_str(at)
        .map_err(|_| {
            ApplyError::Domain(SandboxStoreError::InvalidTransaction(
                "invalid Workspace operation admission time",
            ))
        })?
        .timestamp_millis();
    // A public request can arrive outside the Workspace's assigned shard.
    // Publish the operation and its deadline with immediately claimable custody.
    let mut lease = ActiveOpLease::successor(
        None,
        format!("workspace:{}:create", workspace.id),
        MajorOpKind::CreateWorkspace,
        "workspace-admission".into(),
        admitted_at,
    )
    .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    lease.lease_until_ms = initial_lease_end(admitted_at);
    Ok(lease)
}

// formal: no decision — Serialize the lease.
pub fn lease_bson(lease: &ActiveOpLease) -> Result<Bson, SandboxStoreError> {
    mongodb::bson::serialize_to_bson(lease)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}
