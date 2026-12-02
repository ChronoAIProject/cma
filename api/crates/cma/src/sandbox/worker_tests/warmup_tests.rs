use std::sync::Mutex;

use super::*;
use crate::sandbox::warmup::prepare_environment;
use layer2_core::sandbox::{ProvisioningExecution, WarmSandbox, WarmSandboxPlan, WarmSandboxState};
use layer3_adapter::hosted::{
    HostedAgentOpenSettings, HostedBackend, HostedMutation, HostedMutationReceipt,
};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::v4::InitializeWorkspaceRequest;
use layer3_adapter::wire::ResponseFrame;
use layer3_adapter::{
    AdapterError, AgentSlot, ConversationChannel, ConversationUpdate, RuntimeObservation,
};

struct WarmWorkspaceProbe {
    backend: InMemoryHostedBackend,
    initializations: Mutex<Vec<(RuntimeHandle, InitializeWorkspaceRequest)>>,
}

#[async_trait::async_trait]
impl HostedBackend for WarmWorkspaceProbe {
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
        if let HostedMutation::InitializeWorkspace(initialize) = request {
            self.initializations
                .lock()
                .unwrap()
                .push((handle.clone(), initialize.clone()));
        }
        self.backend.exchange_mutation(handle, request).await
    }

    async fn attach_agent(
        &self,
        handle: &RuntimeHandle,
        slot: &AgentSlot,
        authority_fence: u64,
        conversation: &str,
        worktree: &str,
        settings: HostedAgentOpenSettings,
        updates: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        self.backend
            .attach_agent(
                handle,
                slot,
                authority_fence,
                conversation,
                worktree,
                settings,
                updates,
            )
            .await
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.backend.teardown(handle).await
    }
}

#[tokio::test]
async fn full_warm_environment_has_workspace_worktree_home_and_idle_session_before_credentials() {
    use crate::sandbox::agent_skills::EmptyAgentSkillResolver;
    use crate::sandbox::warmup::prepare_hierarchy_step;
    use layer2_core::profiles::{
        content_digest, AgentProfileRef, WorkspaceLocation, WorkspaceProfileContent,
        WorkspaceProfileRef, WorkspaceProfileSnapshot,
    };
    use layer2_core::sandbox::WarmWorkspacePlan;
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let probe = Arc::new(WarmWorkspaceProbe {
        backend: harness.backend.clone(),
        initializations: Mutex::default(),
    });
    let mut candidate = harness.create().await;
    let mut agent = lifecycle_queue_tests::ready_agent(&candidate, SystemTime::now()).profile;
    agent.digest = content_digest(&agent.content).unwrap();
    let requested = WorkspaceProfileContent {
        name: "warm-research".into(),
        location: WorkspaceLocation::Directory {
            name: "warm-research".into(),
        },
        setup_commands: vec![
            "prepare public dependencies".into(),
            "# cma:after-credentials\nconfigure owner identity".into(),
        ],
        agent_profiles: vec![AgentProfileRef {
            id: agent.id.clone(),
            revision: agent.revision,
        }],
    };
    let content = WorkspaceProfileContent {
        name: "workspace".into(),
        location: WorkspaceLocation::Directory {
            name: "workspace".into(),
        },
        setup_commands: Vec::new(),
        agent_profiles: requested.agent_profiles.clone(),
    };
    let workspace = WorkspaceProfileSnapshot {
        id: layer2_core::WorkspaceProfileId::generate(),
        revision: 1,
        digest: content_digest(&content).unwrap(),
        content,
    };
    candidate.profile.content.workspace_profiles = vec![WorkspaceProfileRef {
        id: workspace.id.clone(),
        revision: 1,
    }];
    candidate.profile.digest = content_digest(&candidate.profile.content).unwrap();
    let mut reaches = candidate.credential.reaches.clone();
    reaches.sort();
    let mut record = WarmSandbox::new(
        WarmSandboxPlan {
            profile: candidate.profile.clone(),
            workspaces: vec![WarmWorkspacePlan {
                profile: workspace,
                agents: vec![agent],
            }],
            reaches,
            runtime_version: runtime_image(),
            execution: ProvisioningExecution::default(),
        },
        layer2_core::now_rfc3339(),
    )
    .unwrap();
    let adapter = CodexAdapter::new(probe.clone(), warm_runtime_spec(&record))
        .with_home_volumes(bind_warm_home(&mut record));
    let identities = (
        record.workspaces[0].id.clone(),
        record.workspaces[0].agents[0].id.clone(),
    );
    let custom_workspace = layer2_core::WorkspaceId::generate();
    for _ in 0..10 {
        record = prepare_environment(&adapter, "test", &record, None)
            .await
            .unwrap();
        if record.state == WarmSandboxState::Bootstrapping
            && record.installed_request_sha256.is_some()
        {
            let first_initialization = probe.initializations.lock().unwrap().is_empty();
            if first_initialization {
                let mut custom = record.clone();
                custom.workspaces[0].id = custom_workspace.clone();
                custom.plan.workspaces[0].profile.content = requested.clone();
                custom.plan.workspaces[0].profile.digest = content_digest(&requested).unwrap();
                assert!(matches!(
                    prepare_hierarchy_step(
                        &adapter,
                        &EmptyAgentSkillResolver,
                        &candidate.owner,
                        &mut custom,
                    )
                    .await,
                    Err(AdapterError::Rejected(reason)) if reason == "runtime credential is not ready"
                ));
                assert!(!custom.workspaces[0].setup_ready);
            }
            prepare_hierarchy_step(
                &adapter,
                &EmptyAgentSkillResolver,
                &candidate.owner,
                &mut record,
            )
            .await
            .unwrap();
        }
        record.validate().unwrap();
        // Exercise the exact durable serialization used after every worker step.
        record = serde_json::from_slice(&serde_json::to_vec(&record).unwrap()).unwrap();
        if record.state == WarmSandboxState::Ready {
            break;
        }
    }
    assert_eq!(record.state, WarmSandboxState::Ready);
    assert_eq!(
        (&record.workspaces[0].id, &record.workspaces[0].agents[0].id),
        (&identities.0, &identities.1)
    );
    let handle = RuntimeHandle::new(&record.runtime.as_ref().unwrap().runtime_id);
    let prepared = harness.backend.snapshot(&handle).await.unwrap();
    assert_eq!(prepared.request.image.uri, record.plan.runtime_version);
    assert!(!prepared.credential_delivered);
    assert_eq!(prepared.workspaces.len(), 1);
    assert_eq!(prepared.worktrees.len(), 1);
    assert_eq!(prepared.homes.len(), 1);
    assert_eq!(prepared.agents.len(), 1);
    assert!(record.workspaces[0].agents[0].conversation_id.is_some());
    assert!(harness.actions.snapshot().is_empty());
    {
        let requests = probe.initializations.lock().unwrap();
        let [(custom_target, custom), (target, initialize)] = requests.as_slice() else {
            panic!("expected one custom attempt and one prepared Workspace initialization");
        };
        assert_eq!(custom_target, &handle);
        assert_eq!(
            custom.request.workspace.workspace_id,
            custom_workspace.as_str()
        );
        assert_eq!(custom.request.workspace.name, "warm-research");
        assert_eq!(
            custom.request.setup.commands,
            ["prepare public dependencies"]
        );
        assert_eq!(target, &handle);
        assert_eq!(
            initialize.request.workspace.workspace_id,
            identities.0.as_str()
        );
        assert_eq!(initialize.request.workspace.name, "workspace");
        assert!(initialize.request.setup.commands.is_empty());
    }
    let mut incomplete = record.clone();
    incomplete.workspaces[0].agents[0].conversation_id = None;
    assert!(incomplete
        .claim(
            &mut candidate.clone(),
            &runtime_image(),
            &layer2_core::now_rfc3339()
        )
        .is_err());
    record
        .claim(
            &mut candidate,
            &runtime_image(),
            &layer2_core::now_rfc3339(),
        )
        .unwrap();
    assert_eq!(candidate.id, record.id);
    assert_eq!(
        candidate.runtime.as_ref().unwrap().runtime_id,
        handle.as_str()
    );
    assert_eq!(record.state, WarmSandboxState::Claimed);
    assert!(record
        .claim(
            &mut candidate.clone(),
            &runtime_image(),
            &layer2_core::now_rfc3339()
        )
        .is_err());
}

struct WarmHome(layer3_adapter::HomeVolumeAttachment);

#[async_trait::async_trait]
impl layer3_adapter::HomeVolumeStore for WarmHome {
    async fn inventory(&self) -> layer3_adapter::Result<Vec<layer3_adapter::HomeVolumeAttachment>> {
        Ok(vec![self.0.clone()])
    }
    async fn prepare(
        &self,
        _: &layer3_adapter::HomeVolumeRequest,
    ) -> layer3_adapter::Result<layer3_adapter::HomeVolumeReceipt> {
        panic!("the warm fixture already has a recorded home")
    }
    async fn verify(
        &self,
        home: &layer3_adapter::HomeVolumeAttachment,
    ) -> layer3_adapter::Result<()> {
        assert_eq!(home, &self.0);
        Ok(())
    }
    async fn remove(
        &self,
        request: &layer3_adapter::HomeVolumeRequest,
        receipt: Option<&layer3_adapter::HomeVolumeReceipt>,
    ) -> layer3_adapter::Result<()> {
        assert_eq!(request, &self.0.request);
        assert_eq!(receipt, Some(&self.0.receipt));
        Ok(())
    }
}

pub(super) fn bind_warm_home(record: &mut WarmSandbox) -> Arc<dyn layer3_adapter::HomeVolumeStore> {
    let mut home = layer2_core::sandbox::SandboxHome::reserve(
        &record.id,
        layer3_adapter::HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "storage".into(),
            capacity_gib: 64,
            template_name: "seed".into(),
            template_generation: "original-seed".into(),
        },
    )
    .unwrap();
    home.bind(layer3_adapter::HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "warm-original".into(),
        storage_generation: "warm-volume-original".into(),
    })
    .unwrap();
    let homes = Arc::new(WarmHome(home.attachment().unwrap()));
    record.home = Some(Box::new(home));
    homes
}

pub(super) fn warm_runtime_spec(record: &WarmSandbox) -> CodexSandboxSpec {
    let mut spec = CodexSandboxSpec::default();
    spec.deployment
        .image
        .uri
        .clone_from(&record.plan.runtime_version);
    spec
}

async fn persistent_warm(harness: &Harness) -> (Arc<dyn SandboxAdapter>, WarmSandbox) {
    let candidate = harness.create().await;
    let mut reaches = candidate.credential.reaches.clone();
    reaches.sort();
    let mut record = WarmSandbox::new(
        WarmSandboxPlan {
            profile: candidate.profile.clone(),
            workspaces: Vec::new(),
            reaches,
            runtime_version: runtime_image(),
            execution: ProvisioningExecution::default(),
        },
        layer2_core::now_rfc3339(),
    )
    .unwrap();
    let homes = bind_warm_home(&mut record);
    let adapter: Arc<dyn SandboxAdapter> = Arc::new(
        CodexAdapter::with_backend(harness.backend.clone(), warm_runtime_spec(&record))
            .with_home_volumes(homes),
    );
    let installing = prepare_environment(adapter.as_ref(), "test", &record, None)
        .await
        .unwrap();
    assert_eq!(installing.state, WarmSandboxState::Bootstrapping);
    assert!(installing.runtime.as_ref().unwrap().boot_id.is_some());
    let ready = prepare_environment(adapter.as_ref(), "test", &installing, None)
        .await
        .unwrap();
    ready.validate().unwrap();
    assert_eq!(ready.state, WarmSandboxState::Ready);
    (adapter, ready)
}

#[tokio::test]
async fn persistent_warm_retirement_releases_capacity_with_historical_boot_identity() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let (adapter, mut record) = persistent_warm(&harness).await;
    let original_runtime = record.runtime.clone();
    assert!(original_runtime.as_ref().unwrap().boot_id.is_some());
    record.state = WarmSandboxState::Retiring;
    record.validate().unwrap();

    let retired = prepare_environment(adapter.as_ref(), "test", &record, None)
        .await
        .unwrap();
    assert_eq!(retired.state, WarmSandboxState::Retired);
    assert!(adapter.runtime_inventory().await.unwrap().is_empty());
    assert!(retired.home.as_ref().unwrap().released);
    assert!(retired.home.as_ref().unwrap().attachment().is_none());
    assert_eq!(retired.runtime, original_runtime);
    retired.validate().unwrap();
    let restored: WarmSandbox =
        serde_json::from_slice(&serde_json::to_vec(&retired).unwrap()).unwrap();
    restored.validate().unwrap();
    assert!(!restored.state.owns_runtime());
    assert!(!restored.state.counts_toward_target());

    // Repeated cleanup remains valid, but a released home can never be
    // republished or claimed as a usable runtime.
    let repeated = prepare_environment(adapter.as_ref(), "test", &restored, None)
        .await
        .unwrap();
    assert_eq!(repeated, restored);
    for state in [
        WarmSandboxState::Preparing,
        WarmSandboxState::Bootstrapping,
        WarmSandboxState::Ready,
        WarmSandboxState::Claimed,
        WarmSandboxState::Retiring,
    ] {
        let mut invalid = restored.clone();
        invalid.state = state;
        assert!(invalid.validate().is_err(), "{state:?}");
    }
}

#[tokio::test]
async fn legacy_cleanup_refuses_preparation_and_claimed_runtime_ownership() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let (adapter, record) = persistent_warm(&harness).await;
    let before = adapter.runtime_inventory().await.unwrap();
    for state in [
        WarmSandboxState::Preparing,
        WarmSandboxState::Bootstrapping,
        WarmSandboxState::Ready,
        WarmSandboxState::Claimed,
    ] {
        let mut invalid = record.clone();
        invalid.state = state;
        assert!(
            crate::sandbox::warmup::retire_environment(adapter.as_ref(), &invalid)
                .await
                .is_err()
        );
        assert_eq!(adapter.runtime_inventory().await.unwrap(), before);
        assert!(!invalid.home.as_ref().unwrap().released);
    }
}

#[tokio::test]
async fn restarted_warm_process_is_retired_even_when_provider_handle_is_still_running() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let (adapter, ready) = persistent_warm(&harness).await;
    let handle = RuntimeHandle::new(&ready.runtime.as_ref().unwrap().runtime_id);
    let original = adapter.runtime_status(&handle).await.unwrap();
    assert!(original.installation_ready);
    assert!(!original.credential_ready);
    harness
        .backend
        .restart_persistent_process(&handle)
        .await
        .unwrap();
    assert!(adapter.runtime_inventory().await.unwrap()[0]
        .lifecycle
        .is_running());
    let checked = prepare_environment(adapter.as_ref(), "test", &ready, None)
        .await
        .unwrap();
    assert_eq!(checked.state, WarmSandboxState::Retiring);
    assert_eq!(checked.runtime, ready.runtime);
    assert!(
        !adapter
            .runtime_status(&handle)
            .await
            .unwrap()
            .credential_ready
    );
    assert!(harness.actions.snapshot().is_empty());
}

#[tokio::test]
async fn credentialed_warm_process_is_never_republished_as_available() {
    use layer2_core::operation_keys::DeterministicKeyTree;
    use layer3_adapter::wire::v4::{
        CredentialPlan, MutationProvenance, RotateCredentialPayload, RuntimeIdentity,
    };
    use layer3_adapter::wire::FencedRequest;

    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let (adapter, ready) = persistent_warm(&harness).await;
    let runtime = ready.runtime.as_ref().unwrap();
    let handle = RuntimeHandle::new(&runtime.runtime_id);
    let home = ready.home.as_ref().unwrap().attachment().unwrap();
    let fence = 1;
    let rt_op_id = DeterministicKeyTree::new(ready.id.as_str(), "fixture-contamination", fence)
        .supervisor_operation_key("rotate_credential")
        .to_string();
    let request = FencedRequest::new_v4(
        fence,
        RotateCredentialPayload {
            rt_op_id,
            credential: CredentialPlan {
                value: layer3_adapter::RuntimeCredential::new("opaque-warm-fixture"),
                custody_generation: Some(1),
                github_route: None,
            },
        },
        MutationProvenance {
            originating_fence: fence,
            runtime: RuntimeIdentity {
                sandbox_id: ready.id.to_string(),
                generation: runtime.provision_generation.unwrap(),
                home_identity: home.identity().unwrap(),
                boot_id: runtime.boot_id.clone().unwrap(),
            },
            workspace_id: None,
        },
    );
    adapter.rotate_credential(&handle, &request).await.unwrap();
    let checked = prepare_environment(adapter.as_ref(), "test", &ready, None)
        .await
        .unwrap();
    assert_eq!(checked.state, WarmSandboxState::Retiring);
    assert_eq!(checked.runtime, ready.runtime);
}
