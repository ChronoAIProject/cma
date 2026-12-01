//! Retained OpenSandbox lifecycle operations use only the runtime control route.
use super::*;
use crate::hosted::{HostedMutation, HostedMutationReceipt};
use crate::wire::v4::{
    CredentialPlan, RestoreAndReopenBatchPayload, RestoreAndReopenBatchReceipt,
    RestoreAndReopenBatchRequest,
};

pub(super) fn retained_reopen_request() -> RestoreAndReopenBatchRequest {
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
        super::restore::retained_provenance(),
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
    assert!(matches!(
        transport.bind_runtime(&handle, "logical-sandbox").await,
        Err(AdapterError::Rejected(_))
    ));

    let result = transport
        .exchange_mutation(
            &handle,
            &HostedMutation::RestoreAndReopen(retained_reopen_request()),
        )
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
    let request = retained_reopen_request();
    let receipt = FencedReceipt::new(
        request.authority_fence,
        RestoreAndReopenBatchReceipt {
            rt_op_id: request.request.rt_op_id.clone(),
            agents: Vec::new(),
        },
    );
    let (transport, provider_task, runtime_task) = transport_fixture(json_response(&receipt)).await;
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

    let provider = request_text(provider_task.await.unwrap());
    assert!(provider.starts_with("GET /v1/sandboxes/runtime-one/endpoints/9090?"));
    let bytes = runtime_task.await.unwrap();
    let text = request_text(bytes);
    let (headers, body) = text.split_once("\r\n\r\n").unwrap();
    assert!(headers.starts_with("POST /proxy/3001/runtime/restore-reopen-batch HTTP/1.1"));
    assert!(headers
        .to_ascii_lowercase()
        .contains("open-sandbox-api-key: provider-secret"));
    assert_eq!(
        serde_json::from_str::<RestoreAndReopenBatchRequest>(body).unwrap(),
        request
    );
}

#[tokio::test]
async fn retained_opensandbox_refuses_an_uncorrelated_reopen_acknowledgement() {
    let request = retained_reopen_request();
    for (fence, operation) in [
        (request.authority_fence, "c".repeat(64)),
        (
            request.authority_fence - 1,
            request.request.rt_op_id.clone(),
        ),
    ] {
        let receipt = FencedReceipt::new(
            fence,
            RestoreAndReopenBatchReceipt {
                rt_op_id: operation,
                agents: Vec::new(),
            },
        );
        let (transport, provider, runtime) = transport_fixture(json_response(&receipt)).await;
        let handle = RuntimeHandle::new("runtime-one");
        transport
            .bind_runtime(&handle, "logical-sandbox")
            .await
            .unwrap();
        assert!(matches!(
            transport
                .exchange_mutation(&handle, &HostedMutation::RestoreAndReopen(request.clone()))
                .await,
            Err(AdapterError::Rejected(_))
        ));
        provider.await.unwrap();
        let wire = request_text(runtime.await.unwrap());
        let (headers, body) = wire.split_once("\r\n\r\n").unwrap();
        assert!(headers.starts_with("POST /proxy/3001/runtime/restore-reopen-batch HTTP/1.1"));
        assert_eq!(
            serde_json::from_str::<RestoreAndReopenBatchRequest>(body).unwrap(),
            request
        );
    }
}
