use super::*;
use crate::responses::v2::controls::fixtures::{
    call, fixture, fixture_with_receipt, intent, request, PATH,
};
use axum::{
    body::Body,
    http::{Method, StatusCode},
    middleware, Router,
};
use layer2_core::{sandbox::store::AgentStore, AgentId};
use serde_json::{json, Value};
use tower::ServiceExt;

#[tokio::test]
async fn control_receipt_lookup_default_off_and_openapi_registered() {
    let f = fixture(true).await;
    let path = format!("{PATH}/lookup");
    let body = intent(&f, json!({"type":"cancel"})).await;
    let ask = |body| {
        request(
            Method::POST,
            &path,
            "owner-a",
            Some("receipt-key"),
            Some(body),
        )
    };
    let disabled = f.router.clone().oneshot(ask(body.clone())).await.unwrap();
    assert_eq!(disabled.status(), StatusCode::NOT_FOUND);
    assert_eq!(disabled.headers()["cache-control"], "private, no-store");
    let enabled = fixture_with_receipt()
        .await
        .router
        .layer(middleware::from_fn(bound_control_receipt_request));
    let unknown = enabled.clone().oneshot(ask(body.clone())).await.unwrap();
    assert_eq!(unknown.status(), StatusCode::OK);
    assert_eq!(unknown.headers()["cache-control"], "private, no-store");
    let bytes = axum::body::to_bytes(unknown.into_body(), 4096)
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap(),
        json!({"state":"unknown"})
    );

    let mut steer = body;
    steer["command"] = json!({"type":"steer","text":"continue"});
    let invalid = enabled.oneshot(ask(steer)).await.unwrap();
    assert_eq!(invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(invalid.headers()["cache-control"], "private, no-store");
    let spec = serde_json::to_value(super::super::document()).unwrap();
    assert_eq!(
        spec["paths"][CONTROL_RECEIPT_PATH]["post"]["responses"]["200"]["content"]
            ["application/json"]["schema"]["$ref"],
        "#/components/schemas/V2ControlReceiptObservation"
    );
    let shapes = spec["components"]["schemas"]["V2ControlReceiptObservation"]["oneOf"]
        .as_array()
        .unwrap();
    assert_eq!(shapes.len(), 2);
}

#[tokio::test]
async fn control_receipt_lookup_preserves_original_target_after_turn_advances() {
    let f = fixture_with_receipt().await;
    let mut body = intent(&f, json!({"type":"cancel"})).await;
    let key = "original exact key";
    let (status, admitted) = call(
        &f.router,
        Method::POST,
        PATH,
        "owner-a",
        Some(key),
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{admitted}");
    let mut next = f
        .store
        .get_agent(&AgentId("agt_fixture".into()))
        .await
        .unwrap()
        .unwrap();
    let previous = next.revision;
    next.revision += 1;
    next.conversation.active_turn = Some(999);
    f.store.save_agent(previous, next.clone()).await.unwrap();
    let enabled = f.router.clone();
    let path = format!("{PATH}/lookup");
    let (status, recovered) = call(
        &enabled,
        Method::POST,
        &path,
        "owner-a",
        Some(key),
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(recovered, json!({"state":"admitted", "control":admitted}));
    assert!(!recovered.to_string().contains(key));
    let (status, _) = call(
        &enabled,
        Method::POST,
        &path,
        "other",
        Some(key),
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    body["expected_agent_revision"] = json!(next.revision);
    let (status, _) = call(
        &enabled,
        Method::POST,
        &path,
        "owner-a",
        Some(key),
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(f.store.get_agent(&next.id).await.unwrap(), Some(next));
}

#[tokio::test(start_paused = true)]
async fn control_receipt_lookup_hanging_ingress_obeys_shared_deadline() {
    let app = Router::new()
        .route(
            CONTROL_RECEIPT_PATH,
            axum::routing::post(
                |Extension(ReceiptDeadline(deadline)): Extension<ReceiptDeadline>| async move {
                    assert_eq!(
                        deadline.saturating_duration_since(Instant::now()),
                        Duration::from_secs(2)
                    );
                    std::future::pending::<StatusCode>().await
                },
            ),
        )
        .layer(middleware::from_fn(
            |request: Request, next: Next| async move {
                // Authentication and body work spend the same ingress budget.
                tokio::time::sleep(Duration::from_secs(3)).await;
                next.run(request).await
            },
        ))
        .layer(middleware::from_fn(bound_control_receipt_request));
    let start = Instant::now();
    let res = app
        .oneshot(
            axum::http::Request::post(format!("{PATH}/lookup"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(res.headers()["cache-control"], "private, no-store");
    assert_eq!(Instant::now() - start, INGRESS_BUDGET);
}
