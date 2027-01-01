//! Build the removal admission for the already locked Workspace and children.

use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    store::SandboxStoreError,
    Workspace, WorkspaceStatus,
};
use layer2_core::WorkspaceId;
use mongodb::bson::{doc, Document};

use crate::sandbox_storage::signed;

pub mod rules;
use rules::{removal_predecessor, RemovalPredecessor};

pub struct WorkspaceRemovalUpdate {
    pub id: WorkspaceId,
    pub lease: ActiveOpLease,
    pub installation: RemovalInstallation,
}

pub enum RemovalInstallation {
    Discarded {
        expected_status: &'static str,
        predicate: Document,
        update: Document,
    },
    Preempt {
        lease_document: Document,
        update: Document,
    },
}

// formal: core — Prepare removal under the exact recorded custody predecessor. | Workspace aggregate and BSON | Preserve the original transition, immediate handoff, victim list, guarded revision and predecessor priority. Also decided by cma_kit_mongo::integer::signed_value. | workspace_removal_admission::rules::removal_predecessor
pub fn prepare_workspace_removal(
    workspace: &mut Workspace,
    previous: Option<&ActiveOpLease>,
    discarded: Option<&ActiveOpLease>,
    now: &str,
    discarded_field: &str,
    workspace_replacement_fields: fn(&Workspace) -> Result<Document, SandboxStoreError>,
    children: impl FnOnce() -> Document,
) -> Result<WorkspaceRemovalUpdate, SandboxStoreError> {
    let expected_status = workspace.status.name();
    let expected_revision = workspace.revision;
    let id = workspace.id.clone();
    workspace
        .transition(WorkspaceStatus::Removing, now.to_string(), None)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    workspace.work.reset_schedule(now.to_string());
    let admitted_at = mongodb::bson::DateTime::parse_rfc3339_str(now)
        .map_err(|_| {
            SandboxStoreError::InvalidTransaction("invalid Workspace removal admission time")
        })?
        .timestamp_millis();
    let source = removal_predecessor(previous.is_some(), discarded.is_some());
    let predecessor = match source {
        RemovalPredecessor::Current => previous,
        RemovalPredecessor::Discarded => discarded,
        RemovalPredecessor::Missing => None,
    };
    let mut lease = ActiveOpLease::successor(
        predecessor,
        format!("workspace:{id}:remove:{}", workspace.revision),
        MajorOpKind::RemoveWorkspace,
        "workspace-admission".into(),
        admitted_at,
    )
    .ok_or(SandboxStoreError::Conflict)?;
    lease.lease_until_ms = admitted_at;
    let mut fields = workspace_replacement_fields(workspace)?;
    fields.insert("workspace_removal_victims", children());
    let lease_document = mongodb::bson::serialize_to_document(&lease)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let cleanup = doc! {"workspace_effect_target": "", "workspace_operation_claim": "", (discarded_field): ""};
    let installation = if matches!(source, RemovalPredecessor::Discarded) {
        let predicate = doc! {
            "revision": signed(expected_revision, "Workspace removal predecessor revision")
                .map_err(SandboxStoreError::Corrupt)?,
        };
        fields.insert("op_lease", lease_document);
        RemovalInstallation::Discarded {
            expected_status,
            predicate,
            update: doc! {"$set": fields, "$unset": cleanup},
        }
    } else {
        RemovalInstallation::Preempt {
            lease_document,
            update: doc! {"$set": fields, "$unset": cleanup},
        }
    };
    Ok(WorkspaceRemovalUpdate {
        id,
        lease,
        installation,
    })
}
