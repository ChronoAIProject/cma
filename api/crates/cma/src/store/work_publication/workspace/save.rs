//! Persist ordinary Workspace execution state under its parent fence.

use super::super::{retry_workspace_write, workspace_deadline, FenceError};
use super::*;

pub(in crate::store) async fn save(
    store: &MongoSandboxStore,
    current: &Workspace,
    workspace: &Workspace,
) -> Result<(), SandboxStoreError> {
    let stage = retry_stage(store.workspace_authority_retry, current, workspace);
    let observe = stage.is_some();
    // The scoped parent fence can abort any Workspace publication before commit.
    let deadline = workspace_deadline(current)?;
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
        && current.operation_kind() == Some(MajorOpKind::CreateWorkspace)
        && current.work.prepare_recovery.is_none();
    if !observe {
        return None;
    }
    let pin = current.status == workspace.status
        && current.is_initial_preparation() == workspace.is_initial_preparation()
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
        super::super::fence_transaction(store, &mut session).await?;
        let result = store.workspaces.update_one(crate::store::work_schema::query(super::super::workspace(doc! {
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
                    target_status = ?workspace.status,
                    target_operation = ?workspace.operation_kind(),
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
        ProvisioningExecution, WorkspaceOrigin, WorkspacePrepareRecovery,
        WorkspacePrepareRecoveryAttempt, WorkspaceSource, WorkspaceWorkState,
    };
    use layer2_core::{SandboxId, SubjectId, WorkspaceId, WorkspaceProfileId};

    fn sample_workspace(status: WorkspaceStatus) -> Workspace {
        let mut work = WorkspaceWorkState::new("2026-09-05T00:01:00Z".into());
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
        for resolved_commit in [None, Some("c".repeat(40))] {
            let mut unpinned = sample_workspace(WorkspaceStatus::Preparing);
            unpinned.resolved_commit = resolved_commit;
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

        let mut prepare = sample_workspace(WorkspaceStatus::Preparing);
        prepare.work.execution = Some(ProvisioningExecution::default());
        let mut setup = prepare.clone();
        setup.resolved_commit = Some("c".repeat(40));
        setup.revision += 1;
        assert_eq!(retry_stage(true, &prepare, &setup), Some("workspace_save"));
    }

    #[test]
    fn retry_stage_returns_none_when_disabled_or_not_observed_preparing_work() {
        let unpinned = sample_workspace(WorkspaceStatus::Preparing);
        let mut pinned = unpinned.clone();
        pinned.work.execution = Some(ProvisioningExecution::default());
        pinned.revision += 1;

        assert_eq!(retry_stage(false, &unpinned, &pinned), None);

        let mut legacy = unpinned.clone();
        legacy.work.authority_protocol = None;
        assert_eq!(retry_stage(true, &legacy, &pinned), None);

        let mut recovering = pinned.clone();
        recovering.work.prepare_recovery = Some(Box::new(WorkspacePrepareRecovery {
            binding_sha256: "d".repeat(64),
            original: recovering.original_prepare_request().unwrap(),
            attempts: vec![WorkspacePrepareRecoveryAttempt {
                operation_id: "recover-prepare".into(),
                requested_by: recovering.owner.clone(),
                admitted_at: recovering.created_at.clone(),
                original_failure: TypedFailure {
                    class: "prepare_failed".into(),
                    detail: "Fixture failure".into(),
                },
                failed: None,
                completion: None,
                initialized_source_commit: None,
                observations: None,
            }],
        }));
        let mut next = recovering.clone();
        next.revision += 1;
        assert_eq!(retry_stage(true, &recovering, &next), None);

        for status in [
            WorkspaceStatus::Removing,
            WorkspaceStatus::Ready,
            WorkspaceStatus::Failed,
            WorkspaceStatus::Removed,
        ] {
            let current = sample_workspace(status);
            let mut next = current.clone();
            next.revision += 1;
            assert_eq!(retry_stage(true, &current, &next), None);
        }
    }
}
