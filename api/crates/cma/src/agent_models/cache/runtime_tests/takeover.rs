use super::*;
use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
use layer3_adapter::wire::v4::{
    BootstrapRuntimePayload, BootstrapRuntimeRequest, CommandPlan, CredentialPlan,
    MutationProvenance, RuntimeIdentity, WorkspacePlan,
};
use layer3_adapter::{
    HomeVolumeAttachment, HomeVolumeRequest, HomeVolumeStore, RuntimeCredential,
    RuntimeProvisionRequest, WorkspaceSource,
};

struct RetainedHome(HomeVolumeAttachment);

#[async_trait::async_trait]
impl HomeVolumeStore for RetainedHome {
    async fn inventory(&self) -> layer3_adapter::Result<Vec<HomeVolumeAttachment>> {
        Ok(vec![self.0.clone()])
    }
    async fn verify(&self, attachment: &HomeVolumeAttachment) -> layer3_adapter::Result<()> {
        assert_eq!(attachment, &self.0);
        Ok(())
    }
    async fn prepare(&self, _: &HomeVolumeRequest) -> layer3_adapter::Result<HomeVolumeReceipt> {
        panic!("discovery must not allocate a Home")
    }
    async fn remove(
        &self,
        _: &HomeVolumeRequest,
        _: Option<&HomeVolumeReceipt>,
    ) -> layer3_adapter::Result<()> {
        panic!("discovery must not remove a Home")
    }
}

#[tokio::test]
async fn cold_replica_lists_selectable_models_only_for_the_retained_ready_boot() {
    let (mut root, _, _) = fixture();
    let settings = CodexSandboxSpec::default();
    let home = Arc::new(RetainedHome(
        root.lifecycle.home.as_ref().unwrap().attachment().unwrap(),
    ));
    let (original, backend) = CodexAdapter::in_memory(settings.clone());
    let original = original.with_home_volumes(home.clone());
    let spec = crate::sandbox::sandbox_spec(&root, "test").unwrap();
    let handle = original
        .provision_runtime(&RuntimeProvisionRequest::new(1, spec))
        .await
        .unwrap();
    let status = original.runtime_status(&handle).await.unwrap();
    let binding = root.runtime.as_mut().unwrap();
    binding.runtime_id = handle.0.clone();
    binding.runtime_version = settings.deployment.image.uri.clone();
    binding.boot_id = Some(status.boot_id.clone());
    let bootstrap = BootstrapRuntimeRequest::new_v4(
        1,
        BootstrapRuntimePayload {
            rt_op_id: "a".repeat(64),
            credential: CredentialPlan {
                value: RuntimeCredential::new("fixture"),
                custody_generation: Some(1),
                github_route: None,
            },
            install: CommandPlan {
                commands: vec![],
                timeout_seconds: 10,
                total_timeout_seconds: 10,
                output_limit_bytes: 1024,
            },
            default_workspace: WorkspacePlan {
                workspace_id: "workspace".into(),
                name: "main".into(),
                source: WorkspaceSource::Init,
                clone_depth: 1,
                repository_connection_id: None,
            },
        },
        MutationProvenance {
            originating_fence: 1,
            runtime: RuntimeIdentity {
                sandbox_id: status.sandbox_id,
                generation: status.generation,
                home_identity: status.home_identity,
                boot_id: status.boot_id,
            },
            workspace_id: None,
        },
    );
    original
        .bootstrap_runtime(&handle, &bootstrap)
        .await
        .unwrap();
    let status = original.runtime_status(&handle).await.unwrap();
    assert!(status.credential_ready && status.installation_ready && status.agent_model_catalog);
    assert_eq!(status.agent_processes, 0);

    for same_boot in [true, false] {
        let cold = CodexAdapter::with_backend(backend.clone(), settings.clone())
            .with_home_volumes(home.clone());
        assert!(matches!(
            cold.runtime_status(&handle).await,
            Err(AdapterError::Unavailable(_))
        ));
        let mut observed_root = root.clone();
        if !same_boot {
            observed_root.runtime.as_mut().unwrap().boot_id = Some("b".repeat(32));
        }
        let owner = observed_root.owner.clone();
        let (reads, agent) = model_reads(observed_root).await;
        let router = agent_models_router(
            reads,
            Arc::new(Catalog::default()),
            CachedModelSupport::wrap(Arc::new(cold), "test", true),
        );
        let before = backend.requests().await.len();
        let (code, _, body) = list_models(&router, &owner, &agent).await;
        assert_eq!(code, StatusCode::OK);
        assert_eq!(body["catalogue"]["status"], "fresh");
        assert_eq!(
            body["runtime"]["status"],
            if same_boot { "supported" } else { "unknown" }
        );
        assert_eq!(body["models"][0]["available"], same_boot);
        let requests = backend.requests().await;
        assert!(
            matches!(&requests[before..], [(target, layer3_adapter::wire::RequestFrame::RuntimeStatus(_))] if target == &handle)
        );
    }
}
