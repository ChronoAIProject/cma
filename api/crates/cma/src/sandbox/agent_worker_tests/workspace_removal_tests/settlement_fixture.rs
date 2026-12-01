use super::*;
use layer2_core::sandbox::store::{
    AgentStore as _, SandboxStore as _, WorkspaceStore as _, WorktreeStore as _,
};
use layer3_adapter::hosted::{HostedBackend, HostedMutation, HostedMutationReceipt};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::{RequestFrame, ResponseFrame};
use layer3_adapter::RuntimeObservation;
use std::collections::VecDeque;

#[tokio::test]
async fn workspace_paused_memory_removal_keeps_exact_incarnation_tombstones() {
    use layer2_core::sandbox::store::{WorkspaceAdmission, WorkspaceAdmissionKind};
    use layer2_core::sandbox::WorktreeStatus;

    let harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let store = &harness.store;
    let original = &harness.workspace;
    let at = rfc3339_at(harness.now);
    let mut agent = harness.admit("offline-removal", Vec::new()).await;
    let mut tree = store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let checkout = tree.path.clone();
    tree.status = WorktreeStatus::Removed;
    tree.path = format!("{}/.worktrees/substitute", original.path);
    tree.revision += 1;
    store
        .save_worktree(tree.revision - 1, tree.clone())
        .await
        .unwrap();
    agent.status = AgentStatus::Deleted;
    agent.deleted_at = Some(at.clone());
    agent.revision += 1;
    store
        .save_agent(agent.revision - 1, agent.clone())
        .await
        .unwrap();

    let active = store
        .get_sandbox(&original.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let mut paused = active.clone();
    paused.status = SandboxStatus::Paused;
    paused.runtime = None;
    paused.revision += 1;
    store
        .save_sandbox(active.revision, paused.clone())
        .await
        .unwrap();
    let request_count = harness.backend.requests().await.len();
    let before_events = store.sandbox_events(&paused.id, 0, 100).await.unwrap();
    assert!(matches!(
        store
            .begin_workspace_removal(&original.id, &original.owner, at.clone())
            .await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert_eq!(
        store.get_workspace(&original.id).await.unwrap().as_ref(),
        Some(original)
    );
    assert!(store
        .pending_workspace_removal_paths(&paused)
        .unwrap()
        .is_empty());
    assert_eq!(
        store.sandbox_events(&paused.id, 0, 100).await.unwrap(),
        before_events
    );

    tree.path = checkout;
    tree.revision += 1;
    store.save_worktree(tree.revision - 1, tree).await.unwrap();
    let removed = store
        .begin_workspace_removal(&original.id, &original.owner, at.clone())
        .await
        .unwrap();
    assert_eq!(removed.status, WorkspaceStatus::Removed);
    let mut expected = vec![
        (original.id.to_string(), original.path.clone()),
        (
            agent.id.to_string(),
            format!("/home/cma/.cma/agents/{}", agent.id),
        ),
    ];
    expected.sort_unstable();
    assert_eq!(
        store.pending_workspace_removal_paths(&paused).unwrap(),
        expected
    );
    let mut different_home = paused.clone();
    different_home.lifecycle.home = None;
    assert_eq!(
        store.pending_workspace_removal_paths(&different_home),
        Err(SandboxStoreError::Conflict)
    );

    let successor = preparing_workspace(&harness, &original.name, &at);
    assert_ne!(successor.id, original.id);
    assert_eq!(successor.path, original.path);
    store
        .admit_workspace(WorkspaceAdmission {
            binding: None,
            workspace: successor.clone(),
            kind: WorkspaceAdmissionKind::Manual,
            event_at: at.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        store
            .begin_workspace_removal(&original.id, &original.owner, at)
            .await
            .unwrap(),
        removed
    );
    assert_eq!(
        store.get_workspace(&successor.id).await.unwrap(),
        Some(successor)
    );
    let current = store.get_sandbox(&paused.id).await.unwrap().unwrap();
    assert_eq!(
        store.pending_workspace_removal_paths(&current).unwrap(),
        expected
    );
    assert_eq!(
        store
            .sandbox_events(&current.id, 0, 100)
            .await
            .unwrap()
            .iter()
            .filter(|event| {
                matches!(&event.kind, SandboxEventKind::WorkspaceRemoved { workspace_id }
                if workspace_id == &original.id)
            })
            .count(),
        1
    );
    assert_eq!(harness.backend.requests().await.len(), request_count);
}

pub(super) enum StopFault {
    ProviderUnavailable,
    AcknowledgementLost,
    StaleAcknowledgement,
    WorkspaceRevisionChanged {
        store: Arc<crate::store::MongoSandboxStore>,
        workspace: Box<Workspace>,
    },
    PublicationAborted {
        client: mongodb::Client,
        app_name: String,
    },
}

pub(super) struct ProofTestBackend {
    pub(super) backend: InMemoryHostedBackend,
    pub(super) faults: Arc<Mutex<VecDeque<StopFault>>>,
}

#[async_trait::async_trait]
impl HostedBackend for ProofTestBackend {
    async fn provision(
        &self,
        request: ProviderSandboxRequest,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.backend.provision(request).await
    }

    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> layer3_adapter::Result<Option<RuntimeObservation>> {
        self.backend.adopt(handle, request).await
    }

    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> layer3_adapter::Result<ResponseFrame> {
        self.backend.exchange(handle, request).await
    }

    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &HostedMutation,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        if !matches!(request, HostedMutation::Stop(_)) {
            return self.backend.exchange_mutation(handle, request).await;
        }
        let fault = self.faults.lock().unwrap().pop_front();
        if matches!(fault, Some(StopFault::ProviderUnavailable)) {
            return Err(AdapterError::Unavailable("runtime Stop timed out".into()));
        }
        let mut receipt = self.backend.exchange_mutation(handle, request).await?;
        match fault {
            Some(StopFault::AcknowledgementLost) => {
                return Err(AdapterError::Unavailable(
                    "Stop acknowledgement was lost".into(),
                ));
            }
            Some(StopFault::StaleAcknowledgement) => {
                let HostedMutationReceipt::Stop(acknowledgement) = &mut receipt else {
                    unreachable!("Stop must return a typed Stop acknowledgement");
                };
                acknowledgement.authority_fence -= 1;
            }
            Some(StopFault::WorkspaceRevisionChanged {
                store,
                mut workspace,
            }) => {
                let revision = workspace.revision;
                workspace.revision += 1;
                store.save_workspace(revision, *workspace).await.unwrap();
            }
            Some(StopFault::PublicationAborted { client, app_name }) => {
                use mongodb::bson::doc;
                client
                    .database("admin")
                    .run_command(doc! {
                        "configureFailPoint": "failCommand",
                        "mode": {"times": 1},
                        "data": {
                            "appName": app_name,
                            "failCommands": ["commitTransaction"],
                            "errorCode": 112_i32,
                            "errorLabels": ["TransientTransactionError"],
                        },
                    })
                    .await
                    .unwrap();
            }
            None | Some(StopFault::ProviderUnavailable) => {}
        }
        Ok(receipt)
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.backend.teardown(handle).await
    }
}
