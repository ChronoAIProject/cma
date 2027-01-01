//! Persist the guarded Workspace state and observe an uncertain publication.

use layer2_core::sandbox::{lifecycle::MajorOpKind, store::SandboxStoreError, Workspace};
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    ClientSession, Collection,
};

use crate::{sandbox_storage::signed, worktrees::rules::cas_matched_one, DOCUMENT_SCHEMA_VERSION};

pub mod rules;
use rules::{save_retry_stage, SaveRetryFacts};

// formal: core — Enable commit observation only for the original preparing claim and select its stage. | Workspace aggregate | Project the current and proposed status, recovery and execution fields to the proved choice. | workspace_publication_save::rules::save_retry_stage
pub fn retry_stage(
    workspace_authority_retry: bool,
    current: &Workspace,
    workspace: &Workspace,
) -> Option<&'static str> {
    save_retry_stage(SaveRetryFacts {
        retry_enabled: workspace_authority_retry,
        renews_ordinary_work: current.work.authority_protocol.is_some(),
        creates_workspace: current.operation_kind() == Some(MajorOpKind::CreateWorkspace),
        has_prepare_recovery: current.work.prepare_recovery.is_some(),
        current_status: current.status.name(),
        target_status: workspace.status.name(),
        current_is_initial: current.is_initial_preparation(),
        target_is_initial: workspace.is_initial_preparation(),
        current_execution: current.work.execution.is_some(),
        target_execution: workspace.work.execution.is_some(),
    })
}

// formal: core — Persist the exact revision and caller-fenced Workspace row. | BSON and MongoDB session | Keep the original refuse guards, lease-preserving replacement and exact matched count. Also decided by cma_kit_mongo::integer::signed_value. | worktrees::rules::cas_matched_one
pub async fn save_in_transaction<E>(
    rows: &Collection<Document>,
    session: &mut ClientSession,
    workspace: &Workspace,
    expected: u64,
    qualify_filter: impl FnOnce(Document, &str) -> Result<Document, SandboxStoreError>,
    replacement: impl FnOnce(&Workspace) -> Result<Vec<Document>, SandboxStoreError>,
) -> Result<(), E>
where
    E: From<SandboxStoreError> + From<mongodb::error::Error>,
{
    let filter = qualify_filter(
        doc! {
            "_id":workspace.id.as_str(),"document_schema_version":DOCUMENT_SCHEMA_VERSION,
            "revision":signed(expected,"Workspace publication revision").map_err(SandboxStoreError::Corrupt)?,
            "channel_reuse_cleanup_execution":{"$exists":false},
            "owned_workspace_cleanup_admission_v1":{"$exists":false},
        },
        workspace.id.as_str(),
    )?;
    let result = rows
        .update_one(filter, replacement(workspace)?)
        .session(session)
        .await?;
    if !cas_matched_one(result.matched_count) {
        return Err(SandboxStoreError::Conflict.into());
    }
    Ok(())
}

// formal: blocked — Read back the exact Workspace with majority read concern. | MongoDB driver | Only a decoded row reaches the comparison as present. layer2_core::sandbox::store::workspace_content_matches judges the stable content. | workspace_publication_save::publication_reads_the_exact_workspace_at_majority
pub async fn observe_publication(
    rows: &Collection<Document>,
    workspace: &Workspace,
    decode: fn(&Document) -> Result<Workspace, SandboxStoreError>,
) -> bool {
    let stored = rows
        .find_one(doc! {"_id":workspace.id.as_str()})
        .read_concern(ReadConcern::majority())
        .await
        .ok()
        .flatten()
        .and_then(|row| decode(&row).ok());
    crate::work_lease_update::workspace_matches(stored.as_ref(), workspace)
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
    use layer2_core::sandbox::{TypedFailure, WorkspaceStatus};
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
