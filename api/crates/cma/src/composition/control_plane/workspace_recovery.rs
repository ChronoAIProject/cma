use std::sync::Arc;

use super::{MongoStores, WorkspaceService};
use crate::connections::ConnectionPrerequisite;
use layer2_core::{
    profiles::{ProfileUseRecorder, WorkspaceProfileStore},
    sandbox::{store::WorkspaceServiceStore, SandboxCredentialPrerequisite},
};
use tokio::sync::Notify;

pub(super) fn compose(
    stores: &MongoStores,
    connections: &Arc<ConnectionPrerequisite>,
    scheduler_wake: &Arc<Notify>,
) -> Arc<WorkspaceService> {
    with_recovery_wake(
        stores.sandbox_model.clone(),
        stores.sandbox_profiles.clone(),
        connections.clone(),
        scheduler_wake,
    )
}

fn with_recovery_wake<S, P>(
    store: Arc<S>,
    profiles: Arc<P>,
    connections: Arc<dyn SandboxCredentialPrerequisite>,
    scheduler_wake: &Arc<Notify>,
) -> Arc<WorkspaceService>
where
    S: WorkspaceServiceStore + 'static,
    P: WorkspaceProfileStore + ProfileUseRecorder + 'static,
{
    let service = WorkspaceService::new(store, profiles).with_connections(connections);
    service.attach_prepare_recovery_wake(Arc::clone(scheduler_wake));
    service
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::agent_access_fixtures::{sandbox, workspace};
    use layer2_core::{
        ids::SubjectId,
        profiles::{content_digest, InMemoryProfileStore},
        sandbox::{
            store::{InMemorySandboxStore, SandboxStore, WorkspaceStore},
            FixedSandboxCredentialPrerequisite, TypedFailure, WorkspaceServiceError,
            WorkspaceStatus,
        },
        Authorization, Caller, Capability,
    };
    use std::time::Duration;

    #[tokio::test(start_paused = true)]
    async fn workspace_prepare_recovery_wakes_the_composed_scheduler() {
        let store = Arc::new(InMemorySandboxStore::default());
        let parent = sandbox("recovery-wake");
        store.create_sandbox(parent.clone()).await.unwrap();
        let mut failed = workspace(&parent, "recovery-wake");
        failed.status = WorkspaceStatus::Failed;
        failed.ready_at = None;
        failed.resolved_commit = None;
        failed.failed = Some(TypedFailure {
            class: "prepare_failed".into(),
            detail: "fixture failure".into(),
        });
        failed.profile.digest = content_digest(&failed.profile.content).unwrap();
        failed.work.execution = Some(Default::default());
        store.create_workspace(failed.clone()).await.unwrap();

        let scheduler_wake = Arc::new(Notify::new());
        let service = with_recovery_wake(
            store.clone(),
            Arc::new(InMemoryProfileStore::default()),
            Arc::new(FixedSandboxCredentialPrerequisite::Ready),
            &scheduler_wake,
        );
        let authorization = || Authorization::new([Capability::UseOwnSandboxes]);
        let foreign = Caller::new(SubjectId("other-owner".into()), authorization());
        assert!(matches!(
            service
                .recover_prepare(&foreign, &failed.id, "recovery")
                .await,
            Err(WorkspaceServiceError::NotFound)
        ));
        assert_eq!(
            store.get_workspace(&failed.id).await.unwrap(),
            Some(failed.clone())
        );
        assert!(
            tokio::time::timeout(Duration::ZERO, scheduler_wake.notified())
                .await
                .is_err()
        );

        let owner = Caller::new(failed.owner.clone(), authorization());
        let admitted = service
            .recover_prepare(&owner, &failed.id, "recovery")
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(1), scheduler_wake.notified())
            .await
            .expect("admitted preparation recovery wakes the Workspace scheduler");
        assert_eq!(admitted.status, WorkspaceStatus::Preparing);
        assert_eq!(
            store.get_workspace(&failed.id).await.unwrap(),
            Some(admitted)
        );
    }
}
