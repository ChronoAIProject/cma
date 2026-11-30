//! A worker's execution-policy save fences its parent in the same transaction.

use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::sandbox::{
    store::SandboxStoreError, Workspace, WorkspaceStatus, WorkspaceWorkStep,
};
use mongodb::{bson::doc, options::ReadConcern};

use super::{retry_workspace_write, workspace_deadline, FenceError};

use crate::store::sandbox_mongo::{
    commit_transaction, signed, start_transaction, CommitOutcome, MongoSandboxStore,
    DOCUMENT_SCHEMA_VERSION,
};

pub(in crate::store) async fn save(
    store: &MongoSandboxStore,
    current: &Workspace,
    workspace: &Workspace,
) -> Result<(), SandboxStoreError> {
    let stage = retry_stage(store.workspace_authority_retry, current, workspace);
    let observe = stage.is_some();
    let deadline = if observe {
        workspace_deadline(current)?
    } else {
        None
    };
    retry_workspace_write(deadline, stage.unwrap_or("workspace_save"), || {
        save_once(store, current.revision, workspace, observe)
    })
    .await
}

fn retry_stage(
    workspace_authority_retry: bool,
    current: &Workspace,
    workspace: &Workspace,
) -> Option<&'static str> {
    let observe = workspace_authority_retry
        && current.work.authority_protocol.is_some()
        && current.status == WorkspaceStatus::Preparing
        && matches!(
            current.work.step,
            WorkspaceWorkStep::Prepare | WorkspaceWorkStep::Setup
        );
    if !observe {
        return None;
    }
    let pin = current.work.step == workspace.work.step
        && current.work.execution.is_none()
        && workspace.work.execution.is_some();
    Some(if pin {
        "pre_effect_pin"
    } else {
        "workspace_save"
    })
}

async fn save_once(
    store: &MongoSandboxStore,
    expected: u64,
    workspace: &Workspace,
    observe_unknown: bool,
) -> Result<(), FenceError> {
    let mut session = store.client.start_session().await?;
    start_transaction(&mut session).await?;
    let outcome = async {
        super::fence_transaction(store, &mut session).await?;
        let result = store.workspaces.update_one(crate::store::work_schema::workspace_query(super::workspace(doc! {
            "_id":workspace.id.as_str(),"document_schema_version":DOCUMENT_SCHEMA_VERSION,
            "revision":signed(expected,"Workspace publication revision").map_err(SandboxStoreError::Corrupt)?,
            "channel_reuse_cleanup_execution":{"$exists":false},
            "owned_workspace_cleanup_admission_v1":{"$exists":false},
        }, workspace.id.as_str())?), crate::store::work_lease_update::replacement(
            crate::store::workspaces::workspace_replacement_fields(workspace)?))
            .session(&mut session).await?;
        if result.matched_count != 1 { return Err(SandboxStoreError::Conflict.into()); }
        Ok(())
    }.await;
    if let Err(error) = outcome {
        if let Err(abort) = session.abort_guarded().await {
            tracing::warn!(error = %abort, "Workspace publication abort was not acknowledged");
        }
        return Err(error);
    }
    match commit_transaction(&mut session).await {
        CommitOutcome::Committed => Ok(()),
        CommitOutcome::Retry(error) => Err(FenceError::Driver(error)),
        CommitOutcome::Unknown(error) => {
            if observe_unknown {
                let durable_target_observed = observe_publication(store, workspace).await;
                tracing::warn!(
                    workspace_id = %workspace.id,
                    target_step = ?workspace.work.step,
                    target_revision = workspace.revision,
                    durable_target_observed,
                    "Workspace publication commit remained unknown"
                );
            }
            // Readback is evidence for recovery. The current caller must not
            // dispatch another effect after an unresolved commit.
            Err(SandboxStoreError::Unavailable(error.to_string()).into())
        }
        CommitOutcome::Failed(error) => {
            Err(SandboxStoreError::Unavailable(error.to_string()).into())
        }
    }
}

async fn observe_publication(store: &MongoSandboxStore, workspace: &Workspace) -> bool {
    let stored = store
        .workspaces
        .find_one(doc! {"_id":workspace.id.as_str()})
        .read_concern(ReadConcern::majority())
        .await
        .ok()
        .flatten()
        .and_then(|row| crate::store::workspaces::read_workspace(&row).ok());
    crate::store::work_lease_update::workspace_matches(stored.as_ref(), workspace)
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::profiles::{
        WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot,
    };
    use layer2_core::sandbox::store::WorkAuthorityProtocol;
    use layer2_core::sandbox::{
        ProvisioningExecution, WorkspaceOrigin, WorkspaceSource, WorkspaceWorkState,
    };
    use layer2_core::{SandboxId, SubjectId, WorkspaceId, WorkspaceProfileId};

    fn sample_workspace(status: WorkspaceStatus, step: WorkspaceWorkStep) -> Workspace {
        let mut work = WorkspaceWorkState::new(step, "2026-09-05T00:01:00Z".into());
        work.authority_protocol = Some(WorkAuthorityProtocol::RenewedV1);
        Workspace {
            id: WorkspaceId("wks_retry_stage".into()),
            sandbox_id: SandboxId("sbx_retry_stage".into()),
            owner: SubjectId("owner".into()),
            origin: WorkspaceOrigin::Manual,
            profile: WorkspaceProfileSnapshot {
                id: WorkspaceProfileId("wkp_retry_stage".into()),
                revision: 1,
                digest: "d".repeat(64),
                content: WorkspaceProfileContent {
                    location: WorkspaceLocation::Directory {
                        name: "project".into(),
                    },
                    name: "project".into(),
                    setup_commands: vec![],
                    agent_profiles: vec![],
                },
            },
            name: "project".into(),
            path: "/home/cma/project".into(),
            source: WorkspaceSource::Empty,
            resolved_commit: None,
            status,
            work,
            next_worktree_number: 1,
            created_at: "2026-09-05T00:00:00Z".into(),
            ready_at: None,
            failed: None,
            removed_at: None,
            revision: 2,
        }
    }

    #[test]
    fn retry_stage_covers_pin_and_other_observed_preparing_saves() {
        for step in [WorkspaceWorkStep::Prepare, WorkspaceWorkStep::Setup] {
            let unpinned = sample_workspace(WorkspaceStatus::Preparing, step);
            let mut pinned = unpinned.clone();
            pinned.work.execution = Some(ProvisioningExecution::default());
            pinned.revision += 1;
            assert_eq!(
                retry_stage(true, &unpinned, &pinned),
                Some("pre_effect_pin")
            );

            let mut retried = pinned.clone();
            retried.work.attempts += 1;
            retried.revision += 1;
            assert_eq!(retry_stage(true, &pinned, &retried), Some("workspace_save"));
        }

        let mut prepare = sample_workspace(WorkspaceStatus::Preparing, WorkspaceWorkStep::Prepare);
        prepare.work.execution = Some(ProvisioningExecution::default());
        let mut setup = prepare.clone();
        setup.work.step = WorkspaceWorkStep::Setup;
        setup.revision += 1;
        assert_eq!(retry_stage(true, &prepare, &setup), Some("workspace_save"));
    }

    #[test]
    fn retry_stage_returns_none_when_disabled_or_not_observed_preparing_work() {
        let unpinned = sample_workspace(WorkspaceStatus::Preparing, WorkspaceWorkStep::Prepare);
        let mut pinned = unpinned.clone();
        pinned.work.execution = Some(ProvisioningExecution::default());
        pinned.revision += 1;

        assert_eq!(retry_stage(false, &unpinned, &pinned), None);

        let mut legacy = unpinned.clone();
        legacy.work.authority_protocol = None;
        assert_eq!(retry_stage(true, &legacy, &pinned), None);

        for (status, step) in [
            (WorkspaceStatus::Removing, WorkspaceWorkStep::Remove),
            (
                WorkspaceStatus::Preparing,
                WorkspaceWorkStep::RecoverPrepare,
            ),
            (WorkspaceStatus::Ready, WorkspaceWorkStep::None),
            (WorkspaceStatus::Failed, WorkspaceWorkStep::None),
            (WorkspaceStatus::Removed, WorkspaceWorkStep::None),
        ] {
            let current = sample_workspace(status, step);
            let mut next = current.clone();
            next.revision += 1;
            assert_eq!(retry_stage(true, &current, &next), None);
        }
    }
}
