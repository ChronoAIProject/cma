//! An audit writer is busy only while communicating with the Activity service.
use super::*;
use axum::{body::Body, http::header, routing::post, Form, Json, Router};
use serde_json::{json, Value};
use std::{collections::BTreeMap, sync::Mutex as StdMutex};
use tokio::{net::TcpListener, sync::Semaphore, task::JoinSet, time::timeout};
use tower::ServiceExt;

async fn listen() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    (listener, url)
}

fn writer(origin: &str) -> Arc<Writer> {
    Arc::new(Writer::new(
        format!("{origin}{PATH}"),
        reqwest::Client::builder().no_proxy().build().unwrap(),
        crate::service_auth::ServiceAuth::static_token(cmaeg_core::channel::Secret::new(
            "audit-fixture",
        )),
    ))
}

#[tokio::test]
async fn audit_writer_posts_the_literal_agent_manager_wire_contract() {
    let (listener, origin) = listen().await;
    let (observed, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let manager = Router::new().route(
        "/api/v1/cmaeg/request-audit",
        post(
            move |headers: axum::http::HeaderMap, Json(body): Json<Value>| {
                let observed = observed.clone();
                async move {
                    observed.send((headers, body)).unwrap();
                    StatusCode::NO_CONTENT
                }
            },
        ),
    );
    let server = tokio::spawn(async move { axum::serve(listener, manager).await.unwrap() });
    let gateway = Router::new()
        .route(
            "/v1/channels",
            post(|| async {
                bind("fixture-actor", Some("fixture-org"), Credential::Bearer)
                    .await
                    .unwrap();
                StatusCode::ACCEPTED
            }),
        )
        .layer(axum::middleware::from_fn_with_state(writer(&origin), audit));
    let response = gateway
        .oneshot(
            Request::post("/v1/channels")
                .header("x-cma-client", "sdk")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let request_id = response.headers()["x-request-id"].to_str().unwrap();
    for expected in [
        json!({
            "stage": "reserve", "request_id": request_id,
            "method": "POST", "route": "/v1/channels",
        }),
        json!({
            "stage": "bind", "request_id": request_id,
            "identity": {
                "subject": "fixture-actor", "scope": "organization",
                "organization": "fixture-org", "credential": "bearer", "client": "sdk",
            },
        }),
        json!({"stage": "finish", "request_id": request_id, "status": 202}),
    ] {
        let (headers, body) = requests.try_recv().unwrap();
        assert_eq!(headers[header::AUTHORIZATION], "Bearer audit-fixture");
        assert_eq!(headers[header::CONTENT_TYPE], "application/json");
        assert_eq!(body, expected);
    }
    assert!(requests.try_recv().is_err());
    server.abort();
}

#[tokio::test]
async fn independent_gateway_sessions_reach_identity_while_audit_storage_is_idle() {
    let (listener, origin) = listen().await;
    let events = Arc::new(StdMutex::new(Vec::new()));
    let entered = Arc::new(Semaphore::new(0));
    let release = Arc::new(Semaphore::new(0));
    let save = {
        let events = events.clone();
        move |Json(event): Json<Event>| {
            events.lock().unwrap().push(event);
            async { StatusCode::NO_CONTENT }
        }
    };
    let introspect = {
        let entered = entered.clone();
        let release = release.clone();
        let origin = origin.clone();
        move |Form(fields): Form<BTreeMap<String, String>>| {
            let entered = entered.clone();
            let release = release.clone();
            let origin = origin.clone();
            async move {
                entered.add_permits(1);
                release.acquire().await.unwrap().forget();
                Json(serde_json::json!({
                    "sub": fields["token"],
                    "iss": origin,
                    "active": true,
                    "token_type": "access",
                    "exp": 4102444800_u64,
                    "permissions": ["cma-eg:channels:read"]
                }))
            }
        }
    };
    let issuer = Router::new()
        .route(PATH, post(save))
        .route("/oauth/introspect", post(introspect));
    let server = tokio::spawn(async move { axum::serve(listener, issuer).await.unwrap() });
    let browser = cma_service_auth::NyxIdAuth::new(
        &origin,
        cma_service_auth::Service::EventGateway,
        "fixture",
        "fixture".into(),
    )
    .unwrap();
    let app = cma_service_auth::session::router(browser)
        .layer(axum::middleware::from_fn_with_state(writer(&origin), audit));
    let mut requests = JoinSet::new();
    for i in 0..100 {
        let app = app.clone();
        requests.spawn(async move {
            let owner = format!("subject-{i}");
            let response = app
                .oneshot(
                    Request::get("/auth/session")
                        .header(header::AUTHORIZATION, format!("Bearer {owner}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            if response.status() == StatusCode::OK {
                let body = axum::body::to_bytes(response.into_body(), 4096)
                    .await
                    .unwrap();
                assert_eq!(
                    serde_json::from_slice::<serde_json::Value>(&body).unwrap()["subject"],
                    owner
                );
                StatusCode::OK
            } else {
                response.status()
            }
        });
    }
    // Each arrival either reaches introspection or receives its first refusal.
    // No elapsed-time assumption is needed to establish the 100-way overlap.
    let mut admitted = 0;
    let mut refused = 0;
    timeout(Duration::from_secs(5), async {
        while admitted + refused < 100 {
            tokio::select! {
                permit = entered.acquire() => {
                    permit.unwrap().forget();
                    admitted += 1;
                }
                result = requests.join_next() => {
                    assert_eq!(result.unwrap().unwrap(), StatusCode::SERVICE_UNAVAILABLE);
                    refused += 1;
                }
            }
        }
    })
    .await
    .unwrap();
    release.add_permits(admitted);
    while let Some(result) = requests.join_next().await {
        assert_eq!(result.unwrap(), StatusCode::OK);
    }
    assert_eq!((admitted, refused), (100, 0));
    let mut by_id = BTreeMap::new();
    for event in events.lock().unwrap().iter() {
        by_id
            .entry(event.request_id().to_owned())
            .or_insert_with(Vec::new)
            .push(event.clone());
    }
    assert_eq!(by_id.len(), 100);
    for events in by_id.values() {
        assert!(
            matches!(events.as_slice(),[Event::Reserve {route,..}, Event::Finish {status:200,..}] if route=="/auth/session")
        );
    }
    server.abort();
}

#[tokio::test]
async fn slow_audit_store_bounds_writes_and_outstanding_anonymous_requests() {
    let (listener, origin) = listen().await;
    let entered = Arc::new(Semaphore::new(0));
    let release = Arc::new(Semaphore::new(0));
    let store = Router::new().route(
        PATH,
        post({
            let entered = entered.clone();
            let release = release.clone();
            move |Json(event): Json<Event>| {
                let entered = entered.clone();
                let release = release.clone();
                async move {
                    if matches!(event, Event::Reserve { .. }) {
                        entered.add_permits(1);
                        release.acquire().await.unwrap().forget();
                    }
                    StatusCode::NO_CONTENT
                }
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, store).await.unwrap() });
    let writer = writer(&origin);
    let app = Router::new()
        .route(
            "/console/signed-out",
            axum::routing::get(|| async { StatusCode::OK }),
        )
        .layer(axum::middleware::from_fn_with_state(writer.clone(), audit));
    let call = || {
        app.clone().oneshot(
            Request::get("/console/signed-out")
                .body(Body::empty())
                .unwrap(),
        )
    };
    let mut requests = JoinSet::new();
    for _ in 0..128 {
        requests.spawn(call());
    }
    timeout(Duration::from_secs(1), async {
        entered.acquire_many(64).await.unwrap().forget();
        while writer.admissions.available_permits() > 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(writer.slots.available_permits(), 0);
    assert_eq!(
        call().await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(entered.available_permits(), 0);
    release.add_permits(128);
    while let Some(result) = requests.join_next().await {
        assert_eq!(result.unwrap().unwrap().status(), StatusCode::OK);
    }
    assert_eq!(entered.available_permits(), 64);
    assert_eq!(writer.slots.available_permits(), 64);
    assert_eq!(writer.admissions.available_permits(), 128);
    server.abort();
}

#[tokio::test(start_paused = true)]
async fn expired_reserve_never_reaches_the_writer_or_dispatches_the_request() {
    let (listener, origin) = listen().await;
    let writes = Arc::new(Semaphore::new(0));
    let store = Router::new().route(
        PATH,
        post({
            let writes = writes.clone();
            move || {
                writes.add_permits(1);
                async { StatusCode::NO_CONTENT }
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, store).await.unwrap() });
    let writer = writer(&origin);
    let hold = writer.slots.acquire_many(64).await.unwrap();
    let handlers = Arc::new(Semaphore::new(0));
    let dispatch = {
        let handlers = handlers.clone();
        move || {
            handlers.add_permits(1);
            async { StatusCode::OK }
        }
    };
    let app = Router::new()
        .route("/v1/channels", post(dispatch))
        .layer(axum::middleware::from_fn_with_state(writer.clone(), audit));
    let request = app.oneshot(Request::post("/v1/channels").body(Body::empty()).unwrap());
    tokio::pin!(request);
    assert!(futures_util::poll!(&mut request).is_pending());
    tokio::time::advance(DEADLINE).await;
    drop(hold);
    assert_eq!(
        request.await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(writes.available_permits(), 0);
    assert_eq!(handlers.available_permits(), 0);
    assert_eq!(writer.admissions.available_permits(), 128);
    server.abort();
}
