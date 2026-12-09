//! Actual Discord HTTP futures held at deterministic revocation boundaries.
use super::{
    fixture::App,
    sender_stop::{digest, SenderStopCoordinator, StopError},
    *,
};
use crate::records::mongo::sender_stop::SenderStopStage::{self, *};
use crate::tools::ToolsRouterState;
use sha2::{Digest as _, Sha256};
use std::{sync::Arc, time::Duration};
use tokio::sync::Barrier;

#[derive(Clone)]
pub(super) struct Gate {
    entered: Arc<Barrier>,
    release: Arc<Barrier>,
}

impl Gate {
    fn new() -> Self {
        Self {
            entered: Arc::new(Barrier::new(2)),
            release: Arc::new(Barrier::new(2)),
        }
    }
    pub async fn pause(&self) {
        self.entered.wait().await;
        self.release.wait().await;
    }
    async fn entered(&self) {
        tokio::time::timeout(Duration::from_secs(5), self.entered.wait())
            .await
            .unwrap();
    }
    async fn release(&self) {
        self.release.wait().await;
    }
}

async fn app(create: bool) -> (App, Arc<super::sender_stop_store::Recording>) {
    let mut app = App::new(if create { None } else { Some(11) }, false).await;
    let mut coordinator = SenderStopCoordinator::new(
        app.state.resolver.record_client(),
        app.state.keys.clone(),
        "https://issuer.example",
    );
    let recording = coordinator.recording();
    app.sender_stop = Arc::new(coordinator);
    (app, recording)
}

fn request(app: &App, create: bool) -> tokio::task::JoinHandle<ThreadReceipt> {
    let state =
        ToolsRouterState::with_sender_stop(app.state.clone(), app.sender_stop.clone()).into_tools();
    let reference = app.reference();
    let caller = AgentCaller {
        key_hash: Sha256::digest(app.key.as_bytes()).into(),
    };
    tokio::spawn(async move {
        if create {
            state
                .create_event_thread(
                    caller,
                    &reference,
                    serde_json::from_value(
                        serde_json::json!({"name":"Review","auto_archive_duration":1440}),
                    )
                    .unwrap(),
                    "sender-stop-create",
                )
                .await
                .unwrap()
        } else {
            state
                .manage_thread(
                    caller,
                    ManageThreadRequest {
                        target: ThreadTarget::Event {
                            event_ref: reference,
                        },
                        action: ThreadAction::Archive,
                        name: None,
                    },
                    "sender-stop-manage",
                )
                .await
                .unwrap()
        }
    })
}

fn http_gate(app: &App, method: &str, path: &str) -> Gate {
    let gate = Gate::new();
    app.memory.lock().unwrap().gate = Some((method.into(), path.into(), gate.clone()));
    gate
}

fn stages(recording: &super::sender_stop_store::Recording) -> Vec<SenderStopStage> {
    recording.stages.lock().unwrap().clone()
}

#[tokio::test]
async fn router_state_enforces_sender_stop_for_rest_and_mcp_and_keeps_legacy_routes_usable() {
    use axum::{body::Body, http::Request};
    use serde_json::{json, Value};
    use tower::ServiceExt;

    for create in [false, true] {
        for mcp in [false, true] {
            for active in [false, true] {
                let (app, recording) = app(create).await;
                app.sender_stop
                    .close_channel(&app.definition, 1, digest(&"disable"))
                    .await
                    .unwrap();
                let router = if active {
                    crate::http::tools::gateway_router(
                        ToolsRouterState::with_sender_stop(
                            app.state.clone(),
                            app.sender_stop.clone(),
                        ),
                        None,
                    )
                } else {
                    crate::http::tools::router(app.state.clone())
                        .merge(crate::mcp::router(app.state.clone()))
                };
                let (name, path, body, arguments) = if create {
                    let body = json!({"name":"Review","auto_archive_duration":1440});
                    (
                        "createEventThread",
                        format!("/v1/events/{}/threads", app.reference().as_str()),
                        body.clone(),
                        json!({"event_ref":app.reference(),"request":body,"idempotency_key":"router-stop"}),
                    )
                } else {
                    let body = json!({"target":app.target(),"action":"archive"});
                    (
                        "manageThread",
                        "/v1/thread-operations".into(),
                        body.clone(),
                        json!({"request":body,"idempotency_key":"router-stop"}),
                    )
                };
                let body = if mcp {
                    json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":arguments}})
                } else {
                    body
                };
                let response = router
                    .oneshot(
                        Request::post(if mcp { "/mcp" } else { &path })
                            .header("authorization", format!("Bearer {}", app.key))
                            .header("content-type", "application/json")
                            .header("idempotency-key", "router-stop")
                            .body(Body::from(body.to_string()))
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(response.status(), 200);
                let bytes = axum::body::to_bytes(response.into_body(), 8192)
                    .await
                    .unwrap();
                let value: Value = serde_json::from_slice(&bytes).unwrap();
                let receipt = if mcp {
                    value["result"]["structuredContent"].clone()
                } else {
                    value
                };
                let receipt: ThreadReceipt = serde_json::from_value(receipt).unwrap();
                if active {
                    assert!(
                        matches!(receipt.outcome, ThreadOutcome::Rejected { ref reason }
                        if reason == "thread_authority_revoked")
                    );
                    assert!(app.writes().is_empty());
                } else {
                    assert_eq!(receipt.outcome, ThreadOutcome::Confirmed);
                    assert_eq!(app.writes().len(), 1);
                }
                assert_eq!(
                    stages(&recording),
                    [Requested, BarrierRecorded, ReceiptRecorded]
                );
            }
        }
    }
}

#[tokio::test]
async fn closing_before_permit_blocks_manage_and_create_without_http_writes() {
    for create in [false, true] {
        let (app, recording) = app(create).await;
        let gate = http_gate(
            &app,
            "GET",
            if create {
                "/api/v10/channels/700"
            } else {
                "/api/v10/channels/99"
            },
        );
        let request = request(&app, create);
        gate.entered().await;
        app.sender_stop
            .close_channel(&app.definition, 1, digest(&"disable"))
            .await
            .unwrap();
        gate.release().await;
        assert!(matches!(
            request.await.unwrap().outcome,
            ThreadOutcome::Rejected { .. }
        ));
        assert!(app.writes().is_empty());
        assert_eq!(
            stages(&recording),
            [Requested, BarrierRecorded, ReceiptRecorded]
        );
    }
}

#[tokio::test]
async fn closing_during_credential_recheck_blocks_an_admitted_but_unsent_request() {
    for create in [false, true] {
        let (app, recording) = app(create).await;
        let gate = Gate::new();
        *app.sender_stop.recheck_gate.lock().unwrap() = Some(gate.clone());
        let request = request(&app, create);
        gate.entered().await;
        let close = app
            .sender_stop
            .close_channel(&app.definition, 1, digest(&"rotate"));
        tokio::pin!(close);
        assert!(futures_util::poll!(&mut close).is_pending());
        assert!(app.sender_stop.is_closing(&app.definition));
        assert_eq!(stages(&recording), [Requested]);
        gate.release().await;
        assert!(matches!(
            request.await.unwrap().outcome,
            ThreadOutcome::Rejected { .. }
        ));
        close.await.unwrap();
        assert!(app.writes().is_empty());
        assert_eq!(
            recording
                .receipt
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .effects
                .unresolved_count,
            0
        );
    }
}

#[tokio::test]
async fn inflight_http_must_complete_before_barrier_and_receipt_are_recorded() {
    for create in [false, true] {
        let (app, recording) = app(create).await;
        let (method, path) = if create {
            ("POST", "/api/v10/channels/98/messages/700/threads")
        } else {
            ("PATCH", "/api/v10/channels/99")
        };
        let gate = http_gate(&app, method, path);
        let request = request(&app, create);
        gate.entered().await;
        let close = app
            .sender_stop
            .close_channel(&app.definition, 1, digest(&"delete"));
        tokio::pin!(close);
        assert!(
            futures_util::poll!(&mut close).is_pending(),
            "revocation must wait for HTTP"
        );
        assert_eq!(stages(&recording), [Requested]);
        assert!(recording.receipt.lock().unwrap().is_none());
        assert_eq!(app.writes().len(), 1);
        gate.release().await;
        assert!(matches!(
            request.await.unwrap().outcome,
            ThreadOutcome::Confirmed
        ));
        close.await.unwrap();
        assert_eq!(
            stages(&recording),
            [Requested, BarrierRecorded, ReceiptRecorded]
        );
        let receipt = recording.receipt.lock().unwrap().clone().unwrap();
        assert!(receipt.effects.high_water > 0);
        assert_eq!(receipt.effects.unresolved_count, 0);
        assert!(receipt.stop_sequence > receipt.barrier_sequence);
    }
}

#[tokio::test]
async fn cancelled_http_keeps_close_pending_without_stop_evidence() {
    let (app, recording) = app(false).await;
    let gate = http_gate(&app, "PATCH", "/api/v10/channels/99");
    let request = request(&app, false);
    gate.entered().await;
    let close = app
        .sender_stop
        .close_channel(&app.definition, 1, digest(&"delete"));
    tokio::pin!(close);
    assert!(futures_util::poll!(&mut close).is_pending());
    request.abort();
    assert!(request.await.unwrap_err().is_cancelled());
    assert!(matches!(close.await, Err(StopError::Uncertain)));
    gate.release().await;
    assert_eq!(stages(&recording), [Requested]);
    assert!(recording.receipt.lock().unwrap().is_none());
}

#[tokio::test]
async fn http_timeout_never_fabricates_a_receipt() {
    let (app, recording) = app(false).await;
    let gate = http_gate(&app, "PATCH", "/api/v10/channels/99");
    let request = request(&app, false);
    gate.entered().await;
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(8)).await;
    assert!(matches!(
        request.await.unwrap().outcome,
        ThreadOutcome::Unknown { .. }
    ));
    assert!(matches!(
        app.sender_stop
            .close_channel(&app.definition, 1, digest(&"delete"))
            .await,
        Err(StopError::Uncertain)
    ));
    gate.release().await;
    assert_eq!(stages(&recording), [Requested]);
}

#[tokio::test]
async fn reconciliation_cannot_bypass_closing_after_an_uncertain_create() {
    let (app, recording) = app(true).await;
    app.memory.lock().unwrap().status = axum::http::StatusCode::BAD_GATEWAY;
    let gate = http_gate(&app, "POST", "/api/v10/channels/98/messages/700/threads");
    let request = request(&app, true);
    gate.entered().await;
    let close = app
        .sender_stop
        .close_channel(&app.definition, 1, digest(&"disable"));
    tokio::pin!(close);
    assert!(futures_util::poll!(&mut close).is_pending());
    let count = app.memory.lock().unwrap().calls.len();
    gate.release().await;
    assert!(matches!(
        request.await.unwrap().outcome,
        ThreadOutcome::Unknown { .. }
    ));
    assert!(matches!(close.await, Err(StopError::Uncertain)));
    assert_eq!(app.memory.lock().unwrap().calls.len(), count);
    assert_eq!(stages(&recording), [Requested]);
}

#[tokio::test]
async fn fresh_thread_read_recovers_unkeyed_publication_after_lost_ack() {
    for create in [false, true] {
        let (app, _) = app(create).await;
        let closed = app
            .sender_stop
            .close_channel(&app.definition, 1, digest(&"rotate"))
            .await
            .unwrap();
        drop(closed);
        app.sender_stop.observe_publication(&app.definition, 1);
        assert!(app.sender_stop.is_closing(&app.definition));
        assert!(app
            .sender_stop
            .begin_dispatch(&app.definition, 1, digest(&"unpublished"))
            .is_err());
        assert!(app.writes().is_empty());
        let blob = cmaeg_core::seal::seal_blob(
            &app.state.keys,
            &serde_json::to_vec(&app.definition.to_blob_json()).unwrap(),
        )
        .unwrap();
        let version = app
            .state
            .resolver
            .record_client()
            .put(
                &app.definition.record_id,
                &app.definition.owner.subject,
                &blob,
                Some(1),
            )
            .await
            .unwrap();
        assert_eq!(version, 2);
        assert!(matches!(
            request(&app, create).await.unwrap().outcome,
            ThreadOutcome::Confirmed
        ));
        assert!(!app.sender_stop.is_closing(&app.definition));
        assert!(app
            .sender_stop
            .begin_dispatch(&app.definition, 1, digest(&"stale"))
            .is_err());
        assert_eq!(app.writes().len(), 1);
    }
}

#[path = "sender_stop_local_tests.rs"]
mod local_tests;
