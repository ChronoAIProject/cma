use std::time::Duration;

use axum::{
    body::{to_bytes, Body},
    extract::State,
    http::Request,
    response::Response,
    routing::post,
    Json, Router,
};
use tower::ServiceExt as _;

use super::*;
use crate::{
    control_auth::{authenticate, ControlAuth},
    link::respond,
    mutation_ledger::Descendants,
};

#[derive(Clone, Default)]
struct Probe {
    entered: Arc<Notify>,
    release: Arc<Notify>,
}

struct ProbePayload {
    request: BootstrapPreparedRuntimePayload,
    probe: Probe,
}

impl IdentifiedPayload for ProbePayload {
    fn rt_op_id(&self) -> &str {
        &self.request.rt_op_id
    }
}

async fn probe_route(
    State((supervisor, probe)): State<(Arc<Supervisor>, Probe)>,
    headers: HeaderMap,
    Json(request): Json<BootstrapPreparedRuntimeRequest>,
) -> Response {
    let fingerprint = mutation_fingerprint(&request.request);
    let request = FencedRequest {
        authority_fence: request.authority_fence,
        provenance: request.provenance,
        startup_access_tool: None,
        request: ProbePayload {
            request: request.request,
            probe,
        },
    };
    let action = Action {
        attach_provider_wait: None,
        name: "bootstrap_observation_probe",
        descendants: Descendants::Preserve,
        home_bound: true,
        sandbox_owner_for_slot: false,
        effect: |_, _, _, payload: ProbePayload| {
            Box::pin(async move {
                if payload.request.rt_op_id.starts_with('3') {
                    panic!("private-panic-detail");
                }
                payload.probe.entered.notify_one();
                payload.probe.release.notified().await;
                Ok(Ok(json!({
                    "rt_op_id": payload.request.rt_op_id,
                    "fixture": "private-receipt",
                })))
            })
        },
        checks: None,
    };
    respond(
        dispatch(
            supervisor,
            headers,
            request,
            Target::Sandbox,
            fingerprint,
            action,
        )
        .await,
        std::convert::identity,
    )
}

#[tokio::test]
async fn runtime_mutation_observation_survives_dropped_waiter_and_records_interruption_once() {
    let (log, _subscriber) = Log::capture();
    let (fixture, supervisor) = Fixture::new_with_supervisor().await;
    let probe = Probe::default();
    let auth = ControlAuth::from_token(fixture.token.clone()).unwrap();
    let router = Router::new()
        .route("/probe", post(probe_route))
        .with_state((supervisor, probe.clone()))
        .layer(axum::middleware::from_fn_with_state(auth, authenticate));
    let request = |fence, operation| {
        Request::post("/probe").header("content-type", "application/json")
            .header("x-cma-runtime-token", &fixture.token)
            .body(Body::from(fixture.envelope(fence, fence, false, json!({
                "rt_op_id": operation,
                "install": {"commands": [], "timeout_s": 1, "total_timeout_s": 2, "output_limit": 1024},
            })).to_string())).unwrap()
    };

    let waiter = tokio::spawn(router.clone().oneshot(request(1, OPERATION.to_owned())));
    tokio::time::timeout(Duration::from_secs(2), probe.entered.notified())
        .await
        .unwrap();
    waiter.abort();
    assert!(waiter.await.unwrap_err().is_cancelled());
    assert!(log.events().is_empty());
    probe.release.notify_one();
    tokio::time::timeout(Duration::from_secs(2), async {
        while log.events().is_empty() {
            log.1.notified().await;
        }
    })
    .await
    .unwrap();

    let interrupted = router.oneshot(request(2, "3".repeat(64))).await.unwrap();
    assert_eq!(interrupted.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = to_bytes(interrupted.into_body(), 4096).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["code"],
        "runtime_mutation_interrupted"
    );
    let events = log.events();
    assert_eq!(events.len(), 2, "{events:#?}");
    assert_fields(&events[0], &["outcome=\"accepted\"", &digest(OPERATION)]);
    assert_fields(
        &events[1],
        &[
            "outcome=\"runtime_mutation_interrupted\"",
            "originating_fence=2",
        ],
    );
    for event in &events {
        assert_redacted(
            event,
            &[
                "private-panic-detail",
                "private-receipt",
                OPERATION,
                &fixture.token,
            ],
        );
    }
}
