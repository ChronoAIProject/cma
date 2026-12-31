use super::*;
use crate::agent_manager::relay::public_access::{
    fixture::{auth, context, fixture, router_with_policy},
    PublicAuthorization, PublicRefusal, PublicRequest,
};
use axum::http::Method;
use layer2_core::sandbox::agent_filesystem::FileWriteTarget;
use std::{
    io::Write,
    sync::{atomic::Ordering, Mutex},
};
use tower::ServiceExt as _;
use tracing::instrument::WithSubscriber as _;

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Log {
    fn dispatch(&self) -> tracing::Dispatch {
        let output = self.clone();
        tracing::Dispatch::new(
            tracing_subscriber::fmt()
                .json()
                .with_current_span(false)
                .with_span_list(false)
                .without_time()
                .with_writer(move || output.clone())
                .finish(),
        )
    }

    fn events(&self, target: &str) -> Vec<serde_json::Value> {
        serde_json::Deserializer::from_slice(&self.0.lock().unwrap())
            .into_iter::<serde_json::Value>()
            .map(Result::unwrap)
            .filter(|event| event["target"] == target)
            .collect()
    }
}

#[test]
fn file_refusal_identifies_only_the_failed_authority_check() {
    let log = Log::default();
    tracing::dispatcher::with_default(&log.dispatch(), || {
        for surface in [Surface::FileRead, Surface::FileWrite] {
            let mut diagnostic = RelayDiagnostic {
                surface,
                request_hash: "opaque-request-hash".into(),
                hop_hash: None,
            };
            diagnostic.correlate_hop(b"synthetic-hop");
            diagnostic.record(Refusal::AuthorityChanged(AuthorityCheck::VerifiedFileOwner));
            diagnostic.record(Refusal::PeerTransport);
        }
    });
    let records = log.events("cma::agent_manager::file_relay");
    assert_eq!(records.len(), 4);
    for (pair, operation) in records.chunks_exact(2).zip(["read", "write"]) {
        assert_eq!(pair[0]["fields"]["operation"], operation);
        assert_eq!(pair[0]["fields"]["authority_check"], "verified_file_owner");
        assert!(pair[1]["fields"].get("authority_check").is_none());
    }
    assert!(!serde_json::to_string(&records)
        .unwrap()
        .contains("synthetic-hop"));
}

#[test]
fn skills_refusal_logs_opaque_correlation_and_typed_reason() {
    let log = Log::default();
    let request = Request::builder()
        .method(Method::HEAD)
        .uri("/api/v1/agents/agt-sensitive/skills")
        .body(axum::body::Body::empty())
        .unwrap();

    tracing::dispatcher::with_default(&log.dispatch(), || {
        let context = DiagnosticContext {
            route: "GET /api/v1/agents/{id}/skills".into(),
            request_hash: "opaque-request-hash".into(),
            worker: "request",
            phase: "request",
        };
        context.sync_scope(|| {
            let mut diagnostic = RelayDiagnostic::from_request(&request).unwrap();
            diagnostic.correlate_hop(b"synthetic-hop");
            diagnostic.record(Refusal::OwnerMissing);
            diagnostic.record(Refusal::AuthorityChanged(AuthorityCheck::SignedOwnerToken));
            diagnostic.record_status(Refusal::PeerResponse, StatusCode::NOT_FOUND);
        });
    });

    let records = log.events("cma::agent_manager::skills_relay");
    assert_eq!(records.len(), 2);
    for event in &records {
        assert_eq!(event["target"], "cma::agent_manager::skills_relay");
        assert_eq!(event["fields"]["http_status"], 503);
        assert_eq!(event["fields"]["request_hash"], "opaque-request-hash");
        assert_eq!(event["fields"]["hop_hash"].as_str().unwrap().len(), 64);
    }
    assert_eq!(records[0]["fields"]["reason"], "owner_missing");
    assert!(records[0]["fields"].get("authority_check").is_none());
    assert_eq!(records[1]["fields"]["reason"], "authority_changed");
    assert_eq!(
        records[1]["fields"]["authority_check"],
        "signed_owner_token"
    );
    let serialized = serde_json::to_string(&records).unwrap();
    assert!(!serialized.contains("agt-sensitive"));
    assert!(!serialized.contains("synthetic-hop"));
}

#[test]
fn control_refusal_records_only_503_with_opaque_request_context() {
    let log = Log::default();
    let request = Request::builder()
        .method(Method::POST)
        .uri("/internal/agent-manager/v1/control/agt-sensitive")
        .header("x-cma-agent-manager-relay", "synthetic-proof")
        .body(axum::body::Body::from("synthetic-body"))
        .unwrap();
    tracing::dispatcher::with_default(&log.dispatch(), || {
        DiagnosticContext {
            route: "POST /internal/agent-manager/v1/control/{agent}".into(),
            request_hash: "opaque-control-hash".into(),
            worker: "request",
            phase: "request",
        }
        .sync_scope(|| {
            let diagnostic = RelayDiagnostic::from_request(&request);
            let refused = super::super::http::unavailable_with(
                diagnostic.as_ref(),
                Refusal::CoordinatorNotReady,
            );
            assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(refused.headers()["retry-after"], "1");
            let moved = peer_live_refusal(
                diagnostic.as_ref(),
                Refusal::OwnerNotLocal,
                super::super::http::unavailable(),
            );
            assert_eq!(moved.status(), StatusCode::SERVICE_UNAVAILABLE);
            let denied = peer_live_forbidden(diagnostic.as_ref(), Refusal::PeerProofMissing);
            assert_eq!(denied.status(), StatusCode::FORBIDDEN);
        });
    });
    let events = log.events("cma::agent_manager::control_relay");
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["fields"]["reason"], "coordinator_not_ready");
    assert_eq!(events[1]["fields"]["reason"], "owner_not_local");
    for event in &events {
        assert_eq!(event["fields"]["request_hash"], "opaque-control-hash");
        assert_eq!(event["fields"]["http_status"], 503);
    }
    let bytes = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    assert!(!bytes.contains("agt-sensitive"));
    assert!(!bytes.contains("synthetic-proof"));
    assert!(!bytes.contains("synthetic-body"));
}

#[test]
fn owner_control_failure_preserves_runtime_status_and_distinguishes_lineage() {
    use super::super::maintenance::{call_failure_response, control_unavailable};
    use layer3_adapter::{agent_sandbox::*, AdapterError};
    let log = Log::default();
    let request = Request::builder()
        .method(Method::POST)
        .uri("/internal/agent-manager/v1/control/agt-test")
        .body(axum::body::Body::empty())
        .unwrap();
    let mut diagnostic = RelayDiagnostic::from_request(&request).unwrap();
    diagnostic.correlate_hop(b"control-proof");
    assert!(diagnostic.hop_hash.is_none());
    tracing::dispatcher::with_default(&log.dispatch(), || {
        let capacity = call_failure_response(
            RuntimeCapacityFailure {
                kind: RuntimePermitKind::Request,
                class: RuntimeWorkloadClass::Control,
                reason: RuntimeCapacityReason::Exhausted,
            }
            .into(),
            Refusal::ControlBindingUnavailable,
        );
        diagnostic.record_control_response(&capacity);
        assert_eq!(capacity.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(capacity.headers()["retry-after"], "1");
        for response in [
            control_unavailable(Refusal::AuthorityChanged(AuthorityCheck::ControlLineage)),
            control_unavailable(Refusal::ControlTransportMissing),
            call_failure_response(
                AdapterError::Unavailable("synthetic-detail".into()),
                Refusal::ControlExchangeFailed,
            ),
            control_unavailable(Refusal::ControlExchangeDeadline),
            call_failure_response(
                AdapterError::Rejected("synthetic-detail".into()),
                Refusal::ControlBindingUnavailable,
            ),
        ] {
            diagnostic.record_control_response(&response);
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(response.headers()["retry-after"], "1");
        }
    });
    let events = log.events("cma::agent_manager::control_relay");
    assert_eq!(events.len(), 5);
    assert_eq!(events[0]["fields"]["authority_check"], "control_lineage");
    assert_eq!(events[1]["fields"]["reason"], "control_transport_missing");
    assert_eq!(events[2]["fields"]["reason"], "control_exchange_failed");
    assert_eq!(events[3]["fields"]["reason"], "control_exchange_deadline");
    assert_eq!(events[4]["fields"]["reason"], "control_binding_unavailable");
    assert!(!events
        .iter()
        .any(|event| event.to_string().contains("synthetic-detail")));
}

struct RefusingAuthorizer(StatusCode);

#[async_trait::async_trait]
impl PublicAuthorization for RefusingAuthorizer {
    async fn authorize(
        &self,
        request: PublicRequest<'_>,
    ) -> Result<Option<FileWriteTarget>, PublicRefusal> {
        assert_eq!(request.method, Method::GET);
        assert!(request.uri.path().ends_with("/skills"));
        Err(self.0.into())
    }
}

#[tokio::test]
async fn routed_skills_authorization_logs_only_the_service_unavailable_refusal() {
    let f = fixture(auth("owner"), "agt-public", "owner").await;
    let log = Log::default();
    for (status, problem, correlation) in [
        (
            StatusCode::SERVICE_UNAVAILABLE,
            "resource_access_unavailable",
            "opaque-unavailable-request",
        ),
        (
            StatusCode::FORBIDDEN,
            "resource_forbidden",
            "opaque-forbidden-request",
        ),
    ] {
        let (router, ownership) =
            router_with_policy(&f, Arc::new(RefusingAuthorizer(status))).await;
        let caller = context("owner");
        let request = Request::builder()
            .method(Method::GET)
            .uri("/api/v1/agents/agt-public/skills")
            .extension(layer1_public::AuthenticatedSubject(
                caller.caller.subject.clone(),
            ))
            .extension(caller)
            .body(axum::body::Body::empty())
            .unwrap();
        let response = DiagnosticContext {
            route: "GET /api/v1/agents/{id}/skills".into(),
            request_hash: correlation.into(),
            worker: "request",
            phase: "request",
        }
        .scope(router.oneshot(request).with_subscriber(log.dispatch()))
        .await
        .unwrap();
        assert_eq!(response.status(), status);
        assert_eq!(
            response.headers()["content-type"],
            "application/problem+json"
        );
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], problem);
        assert_eq!(body["status"], status.as_u16());
        assert_eq!(ownership.calls.load(Ordering::SeqCst), 0);
    }

    let records = log.events("cma::agent_manager::skills_relay");
    assert_eq!(records.len(), 1);
    let fields = &records[0]["fields"];
    assert_eq!(fields["http_status"], 503);
    assert_eq!(fields["reason"], "authorization_unavailable");
    assert_eq!(fields["request_hash"], "opaque-unavailable-request");
    assert!(!records[0].to_string().contains("agt-public"));
}

#[tokio::test]
async fn settings_patch_distinguishes_missing_draining_and_fenced_owners() {
    use crate::agent_manager::relay::public_access::fixture::relay_with_policy;
    use layer2_core::{agent_ownership::OwnershipStore, AgentId};
    use serde_json::json;

    let id = AgentId("agt-settings-fixture".into());
    let f = fixture(auth("owner"), id.as_str(), "owner").await;
    let (relay, store) = relay_with_policy(&f, f.policy.clone()).await;
    async fn refused_handler() -> StatusCode {
        panic!("refused PATCH reached the write handler")
    }
    let router = relay.routes(axum::Router::new().route(
        "/api/v1/agents/{id}/settings",
        axum::routing::patch(refused_handler),
    ));
    let log = Log::default();
    let patch = |correlation: &'static str| {
        let caller = context("owner");
        let request = Request::builder()
            .method(Method::PATCH)
            .uri(format!("/api/v1/agents/{id}/settings"))
            .header("idempotency-key", "fixture-settings-key")
            .extension(layer1_public::AuthenticatedSubject(caller.caller.subject.clone()))
            .extension(caller.caller.authorization.clone())
            .extension(caller)
            .body(axum::body::Body::from(r#"{"model":"fixture-model","reasoning_effort":"high","permission_mode":"autonomous"}"#))
            .unwrap();
        let call = router
            .clone()
            .oneshot(request)
            .with_subscriber(log.dispatch());
        async move {
            let response = DiagnosticContext {
                route: "PATCH /api/v1/agents/{id}/settings".into(),
                request_hash: correlation.into(),
                worker: "request",
                phase: "request",
            }
            .scope(call)
            .await
            .unwrap();
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(response.headers()["retry-after"], "1");
            assert_eq!(response.headers()["cache-control"], "private, no-store");
            let body = axum::body::to_bytes(response.into_body(), 4096)
                .await
                .unwrap();
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
                json!({
                    "type":"about:blank", "title":"Agent owner unavailable", "status":503, "code":"agent_owner_unavailable"
                })
            );
        }
    };

    patch("missing-request").await;
    let first = relay.coordinator.acquire(&id).await.unwrap().unwrap();
    let member = &first.token.instance_id;

    // Advance the durable fence while this coordinator still holds the previous token.
    store.release(&first.token).await.unwrap();
    let successor = store.acquire(&id, member).await.unwrap().unwrap();
    assert!(successor.token.epoch > first.token.epoch);
    assert!(first.is_current());
    patch("fenced-request").await;

    store.heartbeat(member, true).await.unwrap();
    patch("draining-request").await;

    let fields: Vec<_> = log
        .events("cma::agent_manager::settings_relay")
        .into_iter()
        .map(|event| event["fields"].clone())
        .collect();
    assert_eq!(fields.len(), 3, "{fields:?}");
    for (record, hash, reason, check) in [
        (&fields[0], "missing-request", "owner_missing", None),
        (
            &fields[1],
            "fenced-request",
            "authority_changed",
            Some("resolved_owner_token"),
        ),
        (
            &fields[2],
            "draining-request",
            "owner_member_unavailable",
            None,
        ),
    ] {
        let mut expected = json!({"message":"Agent settings relay unavailable","request_hash":hash,"reason":reason});
        if let Some(check) = check {
            expected["authority_check"] = json!(check);
        }
        assert_eq!(record, &expected);
    }
}
