use super::*;

mod agent_controls;
mod native_provider;
use crate::sandbox::{
    agent_worker::{AgentWorker, AgentWorkerConfig, AgentWorkerDependencies},
    workspace_worker::{WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies},
};
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use layer2_core::profiles::content_digest;
use layer2_core::sandbox::binding::*;
use layer2_core::sandbox::store::{AgentStore as _, WorkspaceStore as _, WorktreeStore as _};
use layer2_core::sandbox::{
    AgentService, AgentStatus, FixedSandboxCredentialPrerequisite, WorkspaceService,
    WorkspaceStatus, WorktreeStatus,
};
use layer2_core::CoreError;
use layer3_adapter::wire::{v4::RuntimeIdentity, FencedRequest};
use layer3_adapter::RuntimeCredential;
use serde_json::{json, Value};
use tower::ServiceExt;

struct BindingCustody(Arc<MemoryCredentials>, Arc<InMemorySandboxStore>);
#[async_trait::async_trait]
impl BindingCredentialCustody for BindingCustody {
    async fn retain(
        &self,
        _: &SandboxId,
        _: &SubjectId,
        _: &[ServiceId],
        _: &ProvidedCredential,
    ) -> Result<(), CoreError> {
        unreachable!()
    }
    async fn retain_binding(
        &self,
        binding: &ProviderBinding,
        key: &ProvidedCredential,
    ) -> Result<(), CoreError> {
        binding.require_credential_admission(key)?;
        let material = crate::sandbox::ManagedSandboxCredentials::binding_material(binding, key)?;
        self.0.restore(material);
        Ok(())
    }
    async fn rotate_binding(
        &self,
        binding: &ProviderBinding,
        key: &ProvidedCredential,
    ) -> Result<ProviderBinding, CoreError> {
        let next = binding.rotate_credential(key.sha256(), layer2_core::now_rfc3339())?;
        let sandbox = self
            .1
            .get_sandbox(&binding.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let mut material = crate::sandbox::ManagedSandboxCredentials::binding_material(&next, key)?;
        material.authority.generation = sandbox.credential.next_generation().unwrap();
        let updated = next.admit_credential_delivery(&sandbox, material.authority.clone())?;
        self.0.restore(material);
        self.1
            .save_sandbox(sandbox.revision, updated)
            .await
            .unwrap();
        self.1
            .save_binding(Some(binding.revision), next.clone())
            .await
            .unwrap();
        Ok(next)
    }
    async fn forget_binding(
        &self,
        binding: &ProviderBinding,
        id: &SandboxId,
    ) -> Result<(), CoreError> {
        binding.require_credential_retirement(id)?;
        self.0
            .forget(id, 1)
            .await
            .map_err(|error| CoreError::RuntimeUnavailable(error.to_string()))
    }
}
pub(super) fn service(h: &Harness, profiles: Arc<InMemoryProfileStore>) -> Arc<BindingService> {
    let prerequisite = Arc::new(FixedSandboxCredentialPrerequisite::SetupRequired);
    BindingService::new(
        h.store.clone(),
        BindingResources {
            sandboxes: SandboxService::new(
                h.store.clone(),
                profiles.clone(),
                h.policy.clone(),
                prerequisite.clone(),
            ),
            workspaces: WorkspaceService::new(h.store.clone(), profiles.clone())
                .with_connections(prerequisite.clone()),
            agents: AgentService::new(
                h.store.clone(),
                profiles,
                h.registry.clone(),
                crate::sandbox::runtime_capabilities(h.adapter.capabilities()),
            )
            .with_connections(prerequisite),
        },
        Arc::new(BindingCustody(h.credentials.clone(), h.store.clone())),
        BindingPolicy {
            provider: AgentProvider::default(),
            supported_model_api: "responses".into(),
            bounds: ProfileCapacityBounds {
                min_cpu_millis: 250,
                max_cpu_millis: 8000,
                min_memory_mib: 512,
                max_memory_mib: 16384,
            },
            sandbox: Arc::new(h.policy.clone()),
        },
    )
}
fn request(method: &str, path: &str, body: Option<Value>) -> Request<Body> {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
        .unwrap();
    request
        .extensions_mut()
        .insert(layer1_public::AuthenticatedSubject(SubjectId::new(
            "manager",
        )));
    request.extensions_mut().insert(Authorization::new([
        Capability::ManageGatewayRecords,
        Capability::ManageProviderBindings,
    ]));
    request
}
async fn call(
    app: &Router,
    method: &str,
    path: &str,
    body: Option<Value>,
    status: StatusCode,
) -> Value {
    let response = app
        .clone()
        .oneshot(request(method, path, body))
        .await
        .unwrap();
    let actual = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    assert_eq!(actual, status, "{}", String::from_utf8_lossy(&bytes));
    if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    }
}

fn assert_runtime_requests<T: PartialEq>(
    requests: &[(RuntimeHandle, FencedRequest<T>)],
    handle: &RuntimeHandle,
    receiver: &RuntimeIdentity,
    operation_id: &str,
) {
    assert_eq!(operation_id.len(), 64);
    assert!(operation_id
        .bytes()
        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)));
    let (_, first) = requests.first().expect("expected a v4 runtime request");
    let provenance = first.provenance.as_ref().expect("expected v4 provenance");
    assert_eq!(&provenance.runtime, receiver);
    assert_eq!(provenance.workspace_id, None);
    assert!(provenance.originating_fence > 0);
    let mut fence = provenance.originating_fence;
    for (observed_handle, request) in requests {
        assert_eq!(observed_handle, handle);
        assert!(
            request.request == first.request,
            "runtime replay changed the payload"
        );
        assert_eq!(request.provenance, first.provenance);
        assert!(
            request.authority_fence >= fence,
            "runtime replay regressed the fence"
        );
        fence = request.authority_fence;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn binding_rest_to_hosted_runtime_recovers_and_cleans_up_actual_resources() {
    let h = agent_controls::Fixture::open().await;
    let bindings = h.service();
    let app = layer1_public::rest::binding_router(bindings.clone());
    let path = "/api/v1/cmaeg/bindings/binding-runtime";
    let profile = json!({"schema_version":1,"metadata":{"name":"binding-runtime","owner":{"kind":"human","subject":"owner"},"provider":"cma_codex"},
        "model":{"access":"managed","service":AgentProvider::default().connection_services().managed,"api_type":"responses","model":"test","thinking_effort":"medium"},
        "permission":{"action_mode":"guarded"},"context":{},"environment":{"size":{"cpu_cores":1,"memory_gib":2},"workspace":{"type":"directory","name":"project"},
            "setup_commands":[{"phase":"before_workspace","command":"prepare-runtime"},{"phase":"after_workspace","command":"prepare-workspace"}]}});
    let key = ProvidedCredential::new(format!("nyx_{}", uuid::Uuid::new_v4().simple())).unwrap();
    let body = json!({"schema_version":1,"profile_digest":format!("sha256:{}",content_digest(&profile).unwrap()),"profile":profile,"agent_key":key.expose(),
        "tools":{"native_mcp_url":"https://gateway.example/mcp","nyxid_service_slug":"cmaeg"}});
    let initial = call(&app, "PUT", path, Some(body.clone()), StatusCode::OK).await;
    assert_eq!(initial["state"], "provisioning");
    assert_eq!(
        call(&app, "PUT", path, Some(body.clone()), StatusCode::OK).await,
        initial
    );
    let reservation = h.store.binding("binding-runtime").await.unwrap().unwrap();
    assert_eq!(reservation.key_sha256, key.sha256());
    // A fresh control-plane service resumes only the persisted reservation.
    let bindings = h.service();
    let app = layer1_public::rest::binding_router(bindings.clone());
    let start = SystemTime::now() + Duration::from_secs(1);
    let sandbox_id = SandboxId(initial["sandbox_id"].as_str().unwrap().into());
    for tick in 0..40 {
        bindings.reconcile(20).await.unwrap();
        let now = start + Duration::from_secs(tick);
        if h.store.get_sandbox(&sandbox_id).await.unwrap().is_some() {
            h.worker.run_one(&sandbox_id, now).await.unwrap();
        }
        if call(&app, "GET", path, None, StatusCode::OK).await["state"] == "ready" {
            break;
        }
    }
    assert_eq!(
        call(&app, "GET", path, None, StatusCode::OK).await["state"],
        "ready"
    );
    let provisioned = h.stored(&sandbox_id).await;
    let initial_authority = provisioned.credential.current.as_ref().unwrap();
    assert_eq!(initial_authority.generation, 1);
    assert_eq!(
        initial_authority.provider_key_id,
        format!("provided-{}", key.sha256())
    );
    let bootstraps = h.backend.bootstrap_requests();
    let (_, bootstrap) = bootstraps.first().expect("expected v4 bootstrap");
    let (handle, receiver) = h
        .assert_bootstrap_target(&reservation, &provisioned, bootstrap)
        .await;
    assert_runtime_requests(&bootstraps, &handle, &receiver, &bootstrap.request.rt_op_id);
    assert_eq!(
        bootstrap.request.credential.value,
        RuntimeCredential::new(key.expose())
    );
    assert_eq!(
        bootstrap.request.credential.custody_generation,
        Some(initial_authority.generation)
    );
    assert!(h.backend.rotate_credential_requests().is_empty());
    let conversation_path = format!("{path}/conversations/conversation_runtime");
    let conversation = call(
        &app,
        "PUT",
        &conversation_path,
        Some(json!({})),
        StatusCode::CREATED,
    )
    .await;
    assert_eq!(
        call(
            &app,
            "PUT",
            &conversation_path,
            Some(json!({})),
            StatusCode::OK
        )
        .await,
        conversation
    );
    let agent_id = layer2_core::AgentId(conversation["agent_id"].as_str().unwrap().into());
    for tick in 40..70 {
        bindings.reconcile(20).await.unwrap();
        if h.store.get_agent(&agent_id).await.unwrap().is_some() {
            h.agent_worker
                .run_one(&agent_id, start + Duration::from_secs(tick))
                .await
                .unwrap();
        }
        if h.store
            .binding_conversation("binding-runtime", 1, "conversation_runtime")
            .await
            .unwrap()
            .unwrap()
            .state
            == BindingConversationState::Ready
        {
            break;
        }
    }
    let agent = h.store.get_agent(&agent_id).await.unwrap().unwrap();
    assert_eq!(agent.status, AgentStatus::Ready);
    assert!(agent.conversation.conversation_id.is_some());
    assert_eq!(agent.workspace_id, reservation.workspace_id);
    assert_eq!(
        h.store
            .list_agents(&SubjectId::new("owner"), &PageRequest::default())
            .await
            .unwrap()
            .items
            .len(),
        1
    );
    let worktrees = h
        .store
        .list_worktrees(&agent.workspace_id, &PageRequest::default())
        .await
        .unwrap();
    let [worktree] = worktrees.items.as_slice() else {
        panic!("expected exactly one retained Worktree");
    };
    assert_eq!(worktree.id, agent.worktree_id);
    assert_eq!(worktree.status, WorktreeStatus::Ready);
    let before = h.stored(&sandbox_id).await;
    assert_eq!(before.runtime, provisioned.runtime);
    let rotated_key =
        ProvidedCredential::new(format!("nyx_{}", uuid::Uuid::new_v4().simple())).unwrap();
    let mut rotation_body = body;
    rotation_body["agent_key"] = json!(rotated_key.expose());
    let rotation = call(
        &app,
        "PUT",
        path,
        Some(rotation_body.clone()),
        StatusCode::OK,
    )
    .await;
    assert_eq!(rotation["state"], "provisioning");
    let admitted = h.stored(&sandbox_id).await;
    let replacement = admitted.credential.pending.as_ref().unwrap();
    assert_eq!(admitted.runtime, before.runtime);
    assert_eq!(admitted.credential.current, before.credential.current);
    assert_eq!(replacement.generation, before.credential.key_generation + 1);
    assert_eq!(
        replacement.provider_key_id,
        format!("provided-{}", rotated_key.sha256())
    );
    assert_eq!(
        call(
            &app,
            "PUT",
            path,
            Some(rotation_body.clone()),
            StatusCode::OK
        )
        .await,
        rotation
    );
    assert_eq!(h.stored(&sandbox_id).await, admitted);
    assert!(h.backend.rotate_credential_requests().is_empty());
    for tick in 70..85 {
        h.worker
            .run_due(start + Duration::from_secs(tick))
            .await
            .unwrap();
        bindings.reconcile(20).await.unwrap();
        if call(&app, "GET", path, None, StatusCode::OK).await["state"] == "ready" {
            break;
        }
    }
    let ready = call(&app, "GET", path, None, StatusCode::OK).await;
    assert_eq!(ready["state"], "ready");
    let after = h.stored(&sandbox_id).await;
    assert_eq!(after.status, SandboxStatus::Active);
    assert_eq!(after.runtime, before.runtime);
    assert_eq!(after.credential.key_generation, 2);
    assert_eq!(after.credential.current.as_ref(), Some(replacement));
    assert!(after.credential.pending.is_none());
    assert!(after.credential.revoke_debt.is_empty());
    let retained = h.retained(&sandbox_id).await;
    assert_eq!(retained.len(), 1);
    assert_eq!(&retained[0].authority, replacement);
    assert!(retained[0].value.expose() == rotated_key.expose());
    assert_eq!(
        after.credential.effective_reaches(),
        before.credential.effective_reaches()
    );
    assert_eq!(after.owner, before.owner);
    assert_eq!(h.store.get_agent(&agent_id).await.unwrap().unwrap(), agent);
    assert_eq!(
        h.store
            .binding("binding-runtime")
            .await
            .unwrap()
            .unwrap()
            .generation,
        1
    );
    let rotations = h.backend.rotate_credential_requests();
    let (_, sent_rotation) = rotations.first().expect("expected v4 credential rotation");
    assert_runtime_requests(
        &rotations,
        &handle,
        &receiver,
        &sent_rotation.request.rt_op_id,
    );
    assert_ne!(sent_rotation.request.rt_op_id, bootstrap.request.rt_op_id);
    assert_eq!(
        sent_rotation.request.credential.value,
        RuntimeCredential::new(rotated_key.expose())
    );
    assert_eq!(
        sent_rotation.request.credential.custody_generation,
        Some(replacement.generation)
    );
    assert_eq!(
        call(&app, "PUT", path, Some(rotation_body), StatusCode::OK).await,
        ready
    );
    h.worker
        .run_due(start + Duration::from_secs(85))
        .await
        .unwrap();
    bindings.reconcile(20).await.unwrap();
    assert_eq!(h.stored(&sandbox_id).await, after);
    assert_eq!(h.backend.bootstrap_requests(), bootstraps);
    assert_eq!(h.backend.rotate_credential_requests(), rotations);
    call(
        &app,
        "DELETE",
        &conversation_path,
        None,
        StatusCode::NO_CONTENT,
    )
    .await;
    for tick in 85..115 {
        bindings.reconcile(20).await.unwrap();
        h.agent_worker
            .run_one(&agent_id, start + Duration::from_secs(tick))
            .await
            .unwrap();
        if h.store.get_agent(&agent_id).await.unwrap().unwrap().status == AgentStatus::Deleted {
            break;
        }
    }
    assert_eq!(
        h.store.get_agent(&agent_id).await.unwrap().unwrap().status,
        AgentStatus::Deleted
    );
    assert_eq!(
        h.store
            .get_worktree(&agent.worktree_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorktreeStatus::Removed
    );
    h.backend.assert_agent_resources_removed().await;
    call(&app, "DELETE", path, None, StatusCode::NO_CONTENT).await;
    let retiring_binding = h.store.binding("binding-runtime").await.unwrap().unwrap();
    h.assert_non_native_retirement_refused(&bindings, &retiring_binding)
        .await;
    bindings.reconcile_binding(&retiring_binding).await.unwrap();
    let sealed = h.stored(&sandbox_id).await;
    assert_eq!(sealed.status, SandboxStatus::Retiring);
    assert_eq!(sealed.runtime, after.runtime);
    h.worker.run_due(SystemTime::now()).await.unwrap();
    assert_eq!(h.stored(&sandbox_id).await.status, SandboxStatus::Retiring);
    h.settle_retirement_home(&sealed).await;
    for tick in 115..160 {
        bindings.reconcile(20).await.unwrap();
        h.worker
            .run_due(start + Duration::from_secs(tick))
            .await
            .unwrap();
        if h.store
            .binding("binding-runtime")
            .await
            .unwrap()
            .unwrap()
            .work
            == BindingWork::Idle
        {
            break;
        }
    }
    let retired = h.stored(&sandbox_id).await;
    assert_eq!(retired.status, SandboxStatus::Retired);
    assert!(retired.runtime.is_none());
    assert!(retired.lifecycle.home.unwrap().released);
    assert!(h.retained(&sandbox_id).await.is_empty());
    assert!(h.provider.mint_requests().is_empty());
    h.database.drop().await.unwrap();
}
