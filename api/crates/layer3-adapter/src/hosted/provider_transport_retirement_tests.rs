//! Retained OpenSandbox lifecycle operations use only the runtime control route.
use super::*;
use crate::hosted::{HostedMutation, HostedMutationReceipt};
use crate::wire::v4::{
    CredentialPlan, RestoreAndReopenBatchPayload, RestoreAndReopenBatchReceipt,
    RestoreAndReopenBatchRequest,
};

fn request() -> RestoreAndReopenBatchRequest {
    let (open, _) = super::super::open::open_fixture();
    let mut provenance = open.provenance.unwrap();
    provenance.workspace_id = None;
    FencedRequest::new_v4(
        7,
        RestoreAndReopenBatchPayload {
            rt_op_id: "b".repeat(64),
            credential: CredentialPlan {
                value: crate::RuntimeCredential::new("fixture"),
                custody_generation: Some(1),
                github_route: None,
            },
            pending_dir_tombstones: Vec::new(),
            agents: Vec::new(),
        },
        provenance,
    )
}

#[tokio::test]
async fn retained_opensandbox_rejects_another_runtime_lineage_before_provider_io() {
    let provider = listener().await;
    let transport = ProviderHostedControlTransport::for_retained_opensandbox(SandboxClient::new(
        format!("http://{}", provider.local_addr().unwrap()),
        "fixture",
    ))
    .unwrap();
    let handle = RuntimeHandle::new("runtime-one");
    transport
        .bind_runtime(&handle, "another-sandbox")
        .await
        .unwrap();

    let result = transport
        .exchange_mutation(&handle, &HostedMutation::RestoreAndReopen(request()))
        .await;
    assert!(matches!(result, Err(AdapterError::Rejected(_))));
    assert!(
        tokio::time::timeout(Duration::from_millis(50), provider.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn retained_opensandbox_reopens_without_archive_authority() {
    let runtime = listener().await;
    let provider = listener().await;
    let transport = ProviderHostedControlTransport::for_retained_opensandbox(SandboxClient::new(
        format!("http://{}", provider.local_addr().unwrap()),
        "fixture",
    ))
    .unwrap();
    let provider_task = spawn_http(
        provider,
        json_response(&serde_json::json!({
            "endpoint": format!("{}/proxy/3001", runtime.local_addr().unwrap()),
        })),
    );
    let request = request();
    let receipt = FencedReceipt::new(
        request.authority_fence,
        RestoreAndReopenBatchReceipt {
            rt_op_id: request.request.rt_op_id.clone(),
            agents: Vec::new(),
        },
    );
    let runtime_task = spawn_http(runtime, json_response(&receipt));
    let handle = RuntimeHandle::new("runtime-one");
    transport
        .bind_runtime(&handle, "logical-sandbox")
        .await
        .unwrap();
    assert_eq!(
        transport
            .exchange_mutation(&handle, &HostedMutation::RestoreAndReopen(request.clone()))
            .await
            .unwrap(),
        HostedMutationReceipt::RestoreAndReopen(receipt)
    );

    provider_task.await.unwrap();
    let bytes = runtime_task.await.unwrap();
    let text = request_text(bytes);
    let (headers, body) = text.split_once("\r\n\r\n").unwrap();
    assert!(headers.starts_with("POST /proxy/3001/runtime/restore-reopen-batch HTTP/1.1"));
    assert!(headers
        .to_ascii_lowercase()
        .contains("open-sandbox-api-key: fixture"));
    assert_eq!(
        serde_json::from_str::<RestoreAndReopenBatchRequest>(body).unwrap(),
        request
    );
}
