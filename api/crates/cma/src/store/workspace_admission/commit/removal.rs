//! Install removal custody in the caller's already locked transaction.

use super::*;
use crate::store::work_publication::workspace::guard_error;
use crate::store::workspace_prepare_recovery::{
    discarded_initialization_lease, DISCARDED_INITIALIZATION_LEASE,
};
use cma_am_mongo_primitives::guarded::{
    lifecycle_admission_filter, preempt_with_fence, PreemptionOutcome,
};
use cma_core_store::workspace_removal_admission::{
    prepare_workspace_removal, rules::removal_admitted, RemovalInstallation, WorkspaceRemovalUpdate,
};
use cma_core_store::worktrees::rules::cas_matched_one;
use mongodb::bson::Document;

pub(in crate::store) async fn stage_workspace_removal(
    store: &MongoSandboxStore,
    session: &mut mongodb::ClientSession,
    workspace: &mut Workspace,
    predecessor: &Document,
    previous: Option<&ActiveOpLease>,
    children: &RemovalChildren,
    now: &str,
) -> Result<ActiveOpLease, ApplyError> {
    let discarded = discarded_initialization_lease(predecessor).map_err(ApplyError::Domain)?;
    let WorkspaceRemovalUpdate {
        id,
        lease,
        installation,
    } = prepare_workspace_removal(
        workspace,
        previous,
        discarded.as_ref(),
        now,
        DISCARDED_INITIALIZATION_LEASE,
        workspace_replacement_fields,
        || children.identities(),
    )
    .map_err(ApplyError::Domain)?;
    let outcome = match installation {
        RemovalInstallation::Discarded {
            expected_status,
            predicate,
            update,
        } => {
            let filter = lifecycle_admission_filter(id.as_str(), None, expected_status, predicate)
                .map_err(guard_error)?;
            let updated = store
                .workspaces
                .update_one(filter, update)
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?;
            if !cas_matched_one(updated.matched_count) {
                return Err(ApplyError::Domain(SandboxStoreError::Conflict));
            }
            PreemptionOutcome::Applied {
                fence: lease.op_fence,
            }
        }
        RemovalInstallation::Preempt {
            lease_document,
            update,
        } => preempt_with_fence(
            &store.workspaces,
            session,
            id.as_str(),
            lease_document,
            update,
        )
        .await
        .map_err(guard_error)?,
    };
    let observed = match outcome {
        PreemptionOutcome::Applied { fence } => Some(fence),
        _ => None,
    };
    if removal_admitted(lease.op_fence, observed) {
        Ok(lease)
    } else {
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    }
}
