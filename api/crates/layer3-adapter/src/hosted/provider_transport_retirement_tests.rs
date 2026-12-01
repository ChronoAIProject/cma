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

#[tokio::test]
async fn http_capacity_refusals_release_attachment_history_at_same_origin() {
    use super::super::binding::ATTACHMENT_OPERATION_HISTORY;
    use crate::agent_sandbox::{RuntimeCapacityAuthority, RuntimeCapacityConfig};
    use crate::wire::v4::{PurgeAgentSlotPayload, PurgeAgentSlotReceipt};
    use tokio::io::AsyncWriteExt as _;

    let provider = listener().await;
    let runtime = listener().await;
    let endpoint = format!("{}/proxy/3001", runtime.local_addr().unwrap());
    let mut transport =
        ProviderHostedControlTransport::for_retained_opensandbox(SandboxClient::new(
            format!("http://{}", provider.local_addr().unwrap()),
            "fixture",
        ))
        .unwrap();
    transport.runtime_capacity = RuntimeCapacityAuthority::new(RuntimeCapacityConfig {
        request_limit: 1,
        ..Default::default()
    })
    .unwrap();
    let occupied = transport
        .runtime_capacity
        .acquire_request(RuntimeWorkloadClass::Control)
        .await
        .unwrap();
    let handle = RuntimeHandle::new("runtime-one");
    transport
        .bind_runtime(&handle, "logical-sandbox")
        .await
        .unwrap();
    let (open, _) = super::super::open::open_fixture();
    let provenance = open.provenance.unwrap();
    let slot = open.request.resources.agent_id;
    let purge = |rt_op_id| {
        HostedMutation::PurgeSlot(FencedRequest::new_v4(
            provenance.originating_fence,
            PurgeAgentSlotPayload {
                rt_op_id,
                slot: slot.clone(),
                worktree: None,
            },
            provenance.clone(),
        ))
    };
    let discovery = tokio::spawn(async move {
        let reply = json_response(&serde_json::json!({"endpoint": endpoint}));
        for _ in 0..=ATTACHMENT_OPERATION_HISTORY + 1 {
            let (mut stream, _) = provider.accept().await.unwrap();
            read_request(&mut stream).await;
            stream.write_all(&reply).await.unwrap();
            stream.shutdown().await.unwrap();
        }
    });

    for attempt in 0..=ATTACHMENT_OPERATION_HISTORY {
        assert!(matches!(
            transport
                .exchange_mutation(&handle, &purge(format!("{attempt:064x}")))
                .await,
            Err(AdapterError::RuntimeCapacity(_))
        ));
    }
    assert!(transport.state.lock().await.attachment_order.is_empty());
    assert!(
        tokio::time::timeout(Duration::from_millis(20), runtime.accept())
            .await
            .is_err()
    );
    drop(occupied);

    let rt_op_id = "d".repeat(64);
    let receipt = FencedReceipt::new(
        provenance.originating_fence,
        PurgeAgentSlotReceipt {
            rt_op_id: rt_op_id.clone(),
            slot: slot.clone(),
        },
    );
    let runtime_task = spawn_http(runtime, json_response(&receipt));
    assert_eq!(
        transport
            .exchange_mutation(&handle, &purge(rt_op_id))
            .await
            .unwrap(),
        HostedMutationReceipt::PurgeSlot(receipt)
    );
    discovery.await.unwrap();
    let bytes = runtime_task.await.unwrap();
    assert!(request_text(bytes).starts_with("POST /proxy/3001/runtime/agents/agent-1/purge "));
}

#[tokio::test]
async fn overlapping_attachment_refusals_keep_only_potentially_sent_orders() {
    use crate::wire::v4::PurgeAgentSlotPayload;

    let provider = listener().await;
    let transport = ProviderHostedControlTransport::for_retained_opensandbox(SandboxClient::new(
        format!("http://{}", provider.local_addr().unwrap()),
        "fixture",
    ))
    .unwrap();
    let handle = RuntimeHandle::new("runtime-one");
    let (open, _) = super::super::open::open_fixture();
    let provenance = open.provenance.unwrap();
    let slot = open.request.resources.agent_id;
    let key = (handle.clone(), slot.clone());

    for potentially_sent in [false, true] {
        let operation_id = format!("{:064x}", u8::from(potentially_sent));
        let mutation = HostedMutation::PurgeSlot(FencedRequest::new_v4(
            provenance.originating_fence,
            PurgeAgentSlotPayload {
                rt_op_id: operation_id.clone(),
                slot: slot.clone(),
                worktree: None,
            },
            provenance.clone(),
        ));
        let reserve =
            || transport.attachment_mutation(&handle, &mutation, &provenance, &operation_id);
        let (refused, overlapping) = tokio::join!(reserve(), reserve());
        let mut refused = refused.unwrap();
        let mut overlapping = overlapping.unwrap();
        transport
            .forget_unadmitted_attachment(&handle, &mut refused)
            .await;
        assert_eq!(
            transport.state.lock().await.attachment_order[&key]
                .issued
                .len(),
            1
        );

        if potentially_sent {
            overlapping.dispatch.record_request_started();
            drop(overlapping);
            let mut retry = reserve().await.unwrap();
            transport
                .forget_unadmitted_attachment(&handle, &mut retry)
                .await;
            assert_eq!(
                transport.state.lock().await.attachment_order[&key]
                    .issued
                    .len(),
                1
            );
        } else {
            transport
                .forget_unadmitted_attachment(&handle, &mut overlapping)
                .await;
            assert!(transport.state.lock().await.attachment_order.is_empty());
        }
    }
}

#[tokio::test]
async fn missing_owner_router_releases_same_origin_attachment_orders() {
    use crate::owner_control::OwnerControlRoute;
    use crate::wire::v4::{CredentialPlan, PrepareAgentResourcesPayload};

    let provider = listener().await;
    let transport = ProviderHostedControlTransport::for_retained_opensandbox(SandboxClient::new(
        format!("http://{}", provider.local_addr().unwrap()),
        "fixture",
    ))
    .unwrap()
    .with_owner_router(OwnerControlRoute::new("fixture"));
    let handle = RuntimeHandle::new("runtime-one");
    let (open, receipt) = super::super::open::open_fixture();
    for attempt in 0..=super::super::binding::ATTACHMENT_OPERATION_HISTORY {
        let mutation = HostedMutation::PrepareResources(FencedRequest::new_v4(
            open.authority_fence,
            PrepareAgentResourcesPayload {
                rt_op_id: format!("{attempt:064x}"),
                credential: CredentialPlan {
                    value: crate::RuntimeCredential::new("fixture"),
                    custody_generation: Some(1),
                    github_route: None,
                },
                resources: open.request.resources.clone(),
                conversation_id: receipt.receipt.conversation_id.clone(),
                launch: open.request.launch.clone(),
            },
            open.provenance.clone().unwrap(),
        ));
        assert!(matches!(
            transport.exchange_mutation(&handle, &mutation).await,
            Err(AdapterError::Unavailable(_))
        ));
    }
    assert!(transport.state.lock().await.attachment_order.is_empty());
}
