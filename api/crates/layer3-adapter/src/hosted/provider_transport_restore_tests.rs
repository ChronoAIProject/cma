use super::*;
use crate::hosted::{HostedMutation, HostedMutationReceipt};
use crate::wire::v4::{
    BootstrapRuntimePayload, BootstrapRuntimeReceipt, BootstrapRuntimeRequest, CommandPlan,
    CredentialPlan, MutationProvenance, PublishedWorkspace, RuntimeIdentity, WorkspacePlan,
};

pub(super) fn retained_provenance() -> MutationProvenance {
    MutationProvenance {
        originating_fence: 7,
        runtime: RuntimeIdentity {
            sandbox_id: "logical-sandbox".into(),
            generation: 1,
            home_identity: "a".repeat(43),
            boot_id: "c".repeat(32),
        },
        workspace_id: None,
    }
}

#[tokio::test]
async fn bootstrap_admits_exact_identity_without_archive_access() {
    let request = FencedRequest::new_v4(
        7,
        BootstrapRuntimePayload {
            rt_op_id: "a".repeat(64),
            credential: CredentialPlan {
                github_public_only: false,
                value: crate::RuntimeCredential::new("fixture"),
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
                workspace_id: "main-id".into(),
                name: "main".into(),
                source: crate::WorkspaceSource::Init,
                clone_depth: 1,
                repository_connection_id: None,
            },
        },
        retained_provenance(),
    );
    let receipt = FencedReceipt::new(
        7,
        BootstrapRuntimeReceipt {
            rt_op_id: request.request.rt_op_id.clone(),
            default_workspace: PublishedWorkspace {
                workspace_id: "main-id".into(),
                name: "main".into(),
                path: "/home/cma/main".into(),
                source_commit: None,
                resolved_commit: "c".repeat(40),
            },
            install_commands: vec![],
        },
    );
    let (transport, provider, runtime) = transport_fixture(json_response(&receipt)).await;
    let handle = RuntimeHandle::new("runtime-1");
    transport
        .bind_runtime(&handle, "logical-sandbox")
        .await
        .unwrap();

    assert_eq!(
        transport
            .exchange_mutation(&handle, &HostedMutation::Bootstrap(request.clone()))
            .await
            .unwrap(),
        HostedMutationReceipt::Bootstrap(receipt)
    );
    let provider = request_text(provider.await.unwrap());
    assert!(provider.starts_with("GET /v1/sandboxes/runtime-1/endpoints/9090?"));
    let wire = request_text(runtime.await.unwrap());
    let (headers, body) = wire.split_once("\r\n\r\n").unwrap();
    assert!(headers.starts_with("POST /proxy/3001/runtime/bootstrap HTTP/1.1"));
    assert_eq!(
        serde_json::from_str::<BootstrapRuntimeRequest>(body).unwrap(),
        request
    );
}
