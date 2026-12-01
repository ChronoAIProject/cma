use super::*;
use crate::hosted::{HostedMutation, HostedMutationReceipt};
use crate::wire::v4::{
    BootstrapRuntimePayload, BootstrapRuntimeReceipt, BootstrapRuntimeRequest, CommandPlan,
    CredentialPlan, PublishedWorkspace, WorkspacePlan,
};

#[tokio::test]
async fn bootstrap_admits_exact_identity_without_archive_access() {
    let (open, _) = super::super::open::open_fixture();
    let mut provenance = open.provenance.unwrap();
    provenance.workspace_id = None;
    let request = FencedRequest::new_v4(
        7,
        BootstrapRuntimePayload {
            rt_op_id: "a".repeat(64),
            credential: CredentialPlan {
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
        provenance,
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
    provider.await.unwrap();
    let wire = request_text(runtime.await.unwrap());
    let (headers, body) = wire.split_once("\r\n\r\n").unwrap();
    assert!(headers.starts_with("POST /proxy/3001/runtime/bootstrap HTTP/1.1"));
    assert_eq!(
        serde_json::from_str::<BootstrapRuntimeRequest>(body).unwrap(),
        request
    );
}
