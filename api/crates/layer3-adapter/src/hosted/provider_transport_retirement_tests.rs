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
                github_public_only: false,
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

#[tokio::test]
async fn local_attachment_refusals_release_history_for_fresh_origin() {
    use super::super::binding::ATTACHMENT_OPERATION_HISTORY;
    use crate::wire::v4::{PurgeAgentSlotPayload, PurgeAgentSlotReceipt};

    let provider = listener().await;
    let runtime = listener().await;
    let endpoint = format!("{}/proxy/3001", runtime.local_addr().unwrap());
    let transport = ProviderHostedControlTransport::for_retained_opensandbox(SandboxClient::new(
        format!("http://{}", provider.local_addr().unwrap()),
        "fixture",
    ))
    .unwrap();
    let handle = RuntimeHandle::new("runtime-one");
    let (open, _) = super::super::open::open_fixture();
    let mut provenance = open.provenance.unwrap();
    let slot = open.request.resources.agent_id;
    transport
        .bind_runtime(&handle, "logical-sandbox")
        .await
        .unwrap();
    let mut foreign = provenance.clone();
    foreign.runtime.sandbox_id = "elsewhere".into();
    for attempt in 0..=ATTACHMENT_OPERATION_HISTORY {
        let request = HostedMutation::PurgeSlot(FencedRequest::new_v4(
            7,
            PurgeAgentSlotPayload {
                rt_op_id: format!("{attempt:064x}"),
                slot: slot.clone(),
                worktree: None,
            },
            foreign.clone(),
        ));
        assert!(
            matches!(transport.exchange_mutation(&handle, &request).await,
            Err(AdapterError::Rejected(message)) if message.contains("differs from the bound sandbox"))
        );
    }
    assert!(transport.state.lock().await.attachment_order.is_empty());
    let provider_task = spawn_http(
        provider,
        json_response(&serde_json::json!({"endpoint": endpoint})),
    );
    provenance.originating_fence = 8;
    let rt_op_id = "d".repeat(64);
    let request = HostedMutation::PurgeSlot(FencedRequest::new_v4(
        8,
        PurgeAgentSlotPayload {
            rt_op_id: rt_op_id.clone(),
            slot: slot.clone(),
            worktree: None,
        },
        provenance,
    ));
    let reply = FencedReceipt::new(8, PurgeAgentSlotReceipt { rt_op_id, slot });
    let runtime_task = spawn_http(runtime, json_response(&reply));
    assert_eq!(
        transport
            .exchange_mutation(&handle, &request)
            .await
            .unwrap(),
        HostedMutationReceipt::PurgeSlot(reply)
    );
    provider_task.await.unwrap();
    let bytes = runtime_task.await.unwrap();
    assert!(request_text(bytes).starts_with("POST /proxy/3001/runtime/agents/agent-1/purge "));
}
