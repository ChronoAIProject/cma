use super::*;
use axum::{
    body::{Body, Bytes},
    extract::State,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use layer3_adapter::{
    hosted::{
        HostedControlTransport, HostedMutation, HostedMutationReceipt,
        ProviderHostedControlTransport,
    },
    owner_protocol::{OwnerChallenge, TransportOwner, OWNER_PROTOCOL_VERSION, RECEIVER_LEASE_MS},
    provider::SandboxClient,
    wire::{
        v4::{
            ControlRequest, ControlResponse, MutationProvenance, RuntimeIdentity, StopAgentPayload,
            StopAgentReceipt,
        },
        FencedReceipt, FencedRequest,
    },
    AgentSlot, RuntimeHandle,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Default)]
struct ReceiverState {
    available: AtomicBool,
    attempts: AtomicUsize,
    acknowledged: AtomicUsize,
    stopped: AtomicUsize,
}

async fn stop(
    State(state): State<Arc<ReceiverState>>,
    Json(request): Json<ControlRequest>,
) -> Json<ControlResponse> {
    let ControlRequest::StopAgent(request) = request else {
        panic!("expected a contract-4 StopAgent request");
    };
    assert!(request.provenance.is_some());
    state.stopped.fetch_add(1, Ordering::AcqRel);
    Json(ControlResponse::StopAgent(FencedReceipt::new(
        request.authority_fence,
        StopAgentReceipt {
            rt_op_id: request.request.rt_op_id,
            slot: request.request.slot,
            live_processes: 0,
        },
    )))
}

async fn revoke(
    State(state): State<Arc<ReceiverState>>,
    Json(owner): Json<TransportOwner>,
) -> Response {
    state.attempts.fetch_add(1, Ordering::AcqRel);
    if state.available.load(Ordering::Acquire) {
        state.acknowledged.fetch_add(1, Ordering::AcqRel);
        return Json(serde_json::json!({"protocol": OWNER_PROTOCOL_VERSION, "owner": owner}))
            .into_response();
    }

    let prefix = futures_util::stream::once(async { Ok(Bytes::from_static(b"{")) });
    let reset = futures_util::stream::once(async {
        tokio::time::sleep(Duration::from_millis(20)).await;
        Err(std::io::Error::from(std::io::ErrorKind::ConnectionReset))
    });
    use futures_util::StreamExt;
    Response::new(Body::from_stream(prefix.chain(reset)))
}

async fn runtime() -> (
    ProviderHostedControlTransport,
    Arc<ReceiverState>,
    tokio::task::JoinHandle<()>,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let transport = ProviderHostedControlTransport::for_retained_provider(SandboxClient::new(
        endpoint.clone(),
        "fixture",
    ))
    .unwrap();
    let state = Arc::new(ReceiverState::default());
    let server = Router::new()
        .route(
            "/v1/sandboxes/{id}/endpoints/9090",
            get(move || async move { Json(serde_json::json!({ "endpoint": endpoint })) }),
        )
        .route(
            "/runtime/agents/{id}/manager-ownership/challenge",
            post(|| async {
                Json(OwnerChallenge {
                    protocol: OWNER_PROTOCOL_VERSION,
                    nonce: uuid::Uuid::new_v4().to_string(),
                    valid_for_ms: RECEIVER_LEASE_MS,
                })
            }),
        )
        .route(
            "/runtime/agents/{id}/manager-ownership/confirm",
            post(|Json(body): Json<serde_json::Value>| async move {
                Json(serde_json::json!({"protocol": OWNER_PROTOCOL_VERSION, "owner":body["owner"]}))
            }),
        )
        .route(
            "/runtime/agents/{id}/manager-ownership/revoke",
            post(revoke),
        )
        .route("/runtime/control", post(stop))
        .with_state(state.clone());
    let serve = tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
    (transport, state, serve)
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn production_receiver_body_loss_keeps_both_housekeeping_modes_live() {
    for (combined, receiver_only) in [(true, false), (false, true)] {
        let (client, name, manager, id) = configured(combined, receiver_only).await;
        let (_, healthy_agent) = fixture(
            manager.mongo_store.as_ref().unwrap(),
            "healthy-while-cleanup-pending",
        )
        .await;
        let healthy_id = healthy_agent.id;
        manager.coordinator.activate().await.unwrap();
        let old = manager.coordinator.acquire(&id).await.unwrap().unwrap();
        let (transport, receiver, server) = runtime().await;
        let handle = RuntimeHandle::new("fixture-runtime");
        let sandbox_id = "fixture-sandbox";
        transport.bind_runtime(&handle, sandbox_id).await.unwrap();
        let fence = 7;
        let payload = StopAgentPayload {
            rt_op_id: "a".repeat(64),
            slot: AgentSlot::new(id.as_str()),
        };
        let request = HostedMutation::Stop(FencedRequest::new_v4(
            fence,
            payload.clone(),
            MutationProvenance {
                originating_fence: fence,
                runtime: RuntimeIdentity {
                    sandbox_id: sandbox_id.into(),
                    generation: 1,
                    home_identity: "fixture-home".into(),
                    boot_id: "a".repeat(32),
                },
                workspace_id: Some("fixture-workspace".into()),
            },
        ));

        old.run(async {
            let receipt = transport
                .exchange_mutation(&handle, &request)
                .await
                .unwrap();
            let HostedMutationReceipt::Stop(receipt) = receipt else {
                panic!("expected the StopAgent receipt");
            };
            assert_eq!(receipt.authority_fence, fence);
            assert_eq!(receipt.receipt.rt_op_id, payload.rt_op_id);
            assert_eq!(receipt.receipt.slot, payload.slot);
            assert_eq!(receipt.receipt.live_processes, 0);
        })
        .await
        .unwrap();
        assert_eq!(receiver.stopped.load(Ordering::Acquire), 1);
        manager.maintain_receivers(vec![old.clone()]).await.unwrap();
        if combined {
            manager.maintain_receivers(vec![]).await.unwrap();
        }
        assert_eq!(receiver.attempts.load(Ordering::Acquire), 1);
        assert_eq!(receiver.acknowledged.load(Ordering::Acquire), 0);
        assert!(!old.is_current());
        assert_eq!(
            manager
                .coordinator
                .store
                .owner(&id)
                .await
                .unwrap()
                .unwrap()
                .token,
            old.token
        );

        let healthy = manager
            .coordinator
            .acquire(&healthy_id)
            .await
            .unwrap()
            .unwrap();
        let expires_before = manager
            .coordinator
            .store
            .owner(&healthy_id)
            .await
            .unwrap()
            .unwrap()
            .expires_at_ms;
        // The contained coordinator may skip a tick before its retry schedule is due.
        // Wait for a real extension while the failed receiver still owns its old lease.
        tokio::time::timeout(
            Duration::from_millis(layer2_core::agent_ownership::MEMBER_LEASE_MS),
            async {
                loop {
                    manager.coordinator.maintain().await.unwrap();
                    let renewed = manager
                        .coordinator
                        .store
                        .owner(&healthy_id)
                        .await
                        .unwrap()
                        .unwrap();
                    assert_eq!(renewed.token, healthy.token);
                    if renewed.expires_at_ms > expires_before {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            },
        )
        .await
        .expect("healthy authority must renew while failed receiver cleanup is pending");
        assert_eq!(healthy.run(async { 42 }).await.unwrap(), 42);
        assert!(!*manager.coordinator.failure_signal().borrow());

        receiver.available.store(true, Ordering::Release);
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                manager.maintain_receivers(vec![]).await.unwrap();
                if manager
                    .coordinator
                    .store
                    .owner(&id)
                    .await
                    .unwrap()
                    .is_none()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap();
        manager.maintain_receivers(vec![]).await.unwrap();
        assert_eq!(receiver.acknowledged.load(Ordering::Acquire), 1);
        assert!(healthy.is_current());
        assert!(manager.coordinator.is_ready());
        manager.drain().await.unwrap();
        server.abort();
        client.database(&name).drop().await.unwrap();
    }
}
