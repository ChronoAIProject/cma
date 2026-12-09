use super::*;
use axum::body::Bytes;
use cma_service_auth::NyxIdAuth;

const PARTITION: &str = "/v1/channels/channel/partition";
const CONFIGURATION_VIEW: &str = "/v1/channels/channel/configuration-view";
const RESETS: &str = "/v1/channels/channel/partition/resets";
const RESET_KEY: &str = "partition-reset-test";
const RESET_BODY: &str = r#"{"partition_key":"test/partition","consumer_id":"default","expected_version":3,"expected_agent_id":"previous-agent"}"#;

pub(super) fn routes(auth: NyxIdAuth) -> Router<Arc<Control>> {
    Router::new()
        .route(
            PARTITION,
            get(|| async { Json(json!({"partition": "inspected"})) }),
        )
        .route(
            CONFIGURATION_VIEW,
            get(|| async { Json(json!({"channel_id": "channel"})) }),
        )
        .route(
            RESETS,
            post(|headers: HeaderMap, body: Bytes| async move {
                assert_eq!(headers[header::CONTENT_TYPE], "application/json");
                assert_eq!(headers.get_all("idempotency-key").iter().count(), 1);
                assert_eq!(headers["idempotency-key"], RESET_KEY);
                assert_eq!(body.as_ref(), RESET_BODY.as_bytes());
                Json(json!({"partition": "reset"}))
            }),
        )
        .route_layer(from_fn_with_state(
            auth,
            |State(auth): State<NyxIdAuth>, request: Request, next: Next| async move {
                let principal = match auth.authenticate(request.headers()).await {
                    Ok(principal) => principal,
                    Err(error) => return error.into_response(),
                };
                if principal.subject != "owner" {
                    return StatusCode::NOT_FOUND.into_response();
                }
                let permission = if request.method() == Method::GET {
                    "cma-eg:channels:read"
                } else {
                    "cma-eg:channels:update"
                };
                if let Err(error) = principal.require(permission) {
                    return error.into_response();
                }
                next.run(request).await
            },
        ))
}

#[tokio::test]
async fn partition_inspect_and_reset_reach_gateway_as_channel_owner() {
    let fixture = Fixture::new().await;
    *fixture.control.permissions.write().await = vec![
        "cma-eg:channels:read".into(),
        "cma-eg:channels:update".into(),
    ];

    let inspect_path = format!("{PARTITION}?partition_key=test%2Fpartition&consumer_id=default");
    let inspect = fixture
        .send(fixture.request(Method::GET, &inspect_path))
        .await;
    let mut reset = fixture.post(RESETS);
    reset.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    reset
        .headers_mut()
        .insert("idempotency-key", HeaderValue::from_static(RESET_KEY));
    *reset.body_mut() = Body::from(RESET_BODY);
    let reset = fixture.send(reset).await;

    assert_eq!(
        (inspect.status(), reset.status()),
        (StatusCode::OK, StatusCode::OK),
        "Inspect and Reset responses"
    );
    for (response, partition) in [(inspect, "inspected"), (reset, "reset")] {
        let body = to_bytes(response.into_body(), BODY_LIMIT).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({"partition": partition})
        );
    }
    assert_eq!(
        *fixture.control.requests.read().await,
        vec![(Method::GET, inspect_path), (Method::POST, RESETS.into())]
    );
}

#[tokio::test]
async fn configuration_view_reaches_gateway_on_initial_read_and_refresh() {
    let fixture = Fixture::new().await;
    for _ in 0..2 {
        let response = fixture
            .send(fixture.request(Method::GET, CONFIGURATION_VIEW))
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let body = to_bytes(response.into_body(), BODY_LIMIT).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({"channel_id": "channel"})
        );
    }
    assert_eq!(
        *fixture.control.requests.read().await,
        vec![(Method::GET, CONFIGURATION_VIEW.into()); 2]
    );

    *fixture.control.permissions.write().await = vec!["cma:admin".into()];
    assert_eq!(
        fixture
            .send(fixture.request(Method::GET, CONFIGURATION_VIEW))
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn partition_routes_reject_unlisted_methods_and_paths_before_dispatch() {
    let fixture = Fixture::new().await;
    for (method, path) in [
        (Method::POST, PARTITION),
        (Method::HEAD, PARTITION),
        (Method::GET, RESETS),
        (Method::DELETE, RESETS),
        (Method::GET, "/v1/channels/a%2Fb/partition"),
        (Method::POST, "/v1/channels/../partition/resets"),
        (Method::GET, "/v1/channels/channel/partition/"),
        (Method::POST, "/v1/channels/channel/partition/resets/extra"),
        (Method::POST, CONFIGURATION_VIEW),
        (Method::HEAD, CONFIGURATION_VIEW),
        (Method::GET, "/v1/channels/a%2Fb/configuration-view"),
    ] {
        let mut request = fixture.post(path);
        *request.method_mut() = method.clone();
        assert_eq!(
            fixture.send(request).await.status(),
            StatusCode::NOT_FOUND,
            "{method} {path}"
        );
    }
    assert!(fixture.control.requests.read().await.is_empty());
}
