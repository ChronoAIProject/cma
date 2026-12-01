//! Removal admission after the Workspace and parent locks have been acquired.

use super::*;
use mongodb::bson::Document;

/// Install the removal operation while the caller holds the Workspace and parent locks.
pub(in crate::store) async fn stage_workspace_removal(
    store: &MongoSandboxStore,
    session: &mut mongodb::ClientSession,
    workspace: &mut Workspace,
    predecessor: &Document,
    previous: Option<&ActiveOpLease>,
    children: &RemovalChildren,
    now: &str,
) -> Result<ActiveOpLease, ApplyError> {
    use crate::store::work_publication::workspace::guard_error;
    use crate::store::workspace_prepare_recovery::{
        discarded_initialization_lease, DISCARDED_INITIALIZATION_LEASE,
    };
    use cma_am_mongo_primitives::guarded::{
        lifecycle_admission_filter, preempt_with_fence, PreemptionOutcome,
    };
    let expected_status = workspace.status.name();
    let expected_revision = workspace.revision;
    let discarded = discarded_initialization_lease(predecessor).map_err(ApplyError::Domain)?;
    let id = workspace.id.clone();
    workspace
        .transition(WorkspaceStatus::Removing, now.to_string(), None)
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    workspace.work.reset_schedule(now.to_string());
    let admitted_at = mongodb::bson::DateTime::parse_rfc3339_str(now)
        .map_err(|_| {
            ApplyError::Domain(SandboxStoreError::InvalidTransaction(
                "invalid Workspace removal admission time",
            ))
        })?
        .timestamp_millis();
    let mut lease = ActiveOpLease::successor(
        previous.or(discarded.as_ref()),
        format!("workspace:{id}:remove:{}", workspace.revision),
        MajorOpKind::RemoveWorkspace,
        "workspace-admission".into(),
        admitted_at,
    )
    .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    lease.lease_until_ms = admitted_at;
    let mut fields = workspace_replacement_fields(workspace).map_err(ApplyError::Domain)?;
    fields.insert("workspace_removal_victims", children.identities());
    let lease_document = mongodb::bson::serialize_to_document(&lease)
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    let cleanup = doc! {"workspace_effect_target": "", "workspace_operation_claim": "", DISCARDED_INITIALIZATION_LEASE: ""};
    let outcome = if discarded.is_some() && previous.is_none() {
        let filter = lifecycle_admission_filter(
            id.as_str(),
            None,
            expected_status,
            doc! {
                "revision": signed(expected_revision, "Workspace removal predecessor revision")
                    .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?,
            },
        )
        .map_err(guard_error)?;
        fields.insert("op_lease", lease_document);
        let updated = store
            .workspaces
            .update_one(filter, doc! {"$set": fields, "$unset": cleanup})
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        if updated.matched_count != 1 {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        PreemptionOutcome::Applied {
            fence: lease.op_fence,
        }
    } else {
        preempt_with_fence(
            &store.workspaces,
            session,
            id.as_str(),
            lease_document,
            doc! {"$set": fields, "$unset": cleanup},
        )
        .await
        .map_err(guard_error)?
    };
    match outcome {
        PreemptionOutcome::Applied { fence } if fence == lease.op_fence => Ok(lease),
        _ => Err(ApplyError::Domain(SandboxStoreError::Conflict)),
    }
}
