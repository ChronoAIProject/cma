use super::*;
use crate::upstream::CredentialHolder;
use crate::upstream_target::TargetBase;
use axum::{extract::Request, http::Method, routing::any, Json, Router};
use layer3_adapter::CredentialFrame;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tower::ServiceExt as _;

#[tokio::test(start_paused = true)]
async fn github_approval_budget_is_canonical_and_consumed_from_ingress() {
    let received_at = Instant::now();
    let mut headers = HeaderMap::new();
    assert_eq!(
        WriteBudget::plan(&headers, received_at)
            .unwrap()
            .approval_seconds,
        80
    );
    for (raw, seconds) in [("010", 10), ("80", 80), ("300", 300)] {
        headers.insert(APPROVAL_WAIT, raw.parse().unwrap());
        let budget = WriteBudget::plan(&headers, received_at).unwrap();
        let mut request =
            reqwest::Request::new(Method::POST, "http://fixture.invalid/".parse().unwrap());
        assert_eq!(budget.approval_seconds, seconds);
        budget.prepare(&mut request).unwrap();
        assert_eq!(request.headers()[APPROVAL_WAIT], seconds.to_string());
        assert_eq!(
            request.timeout().copied(),
            Some(Duration::from_secs(seconds + 20))
        );
    }
    for raw in [
        "",
        "+10",
        "-1",
        "9",
        "301",
        "80, 80",
        "18446744073709551616",
    ] {
        headers.insert(APPROVAL_WAIT, raw.parse().unwrap());
        assert!(matches!(
            WriteBudget::plan(&headers, received_at),
            Err(BudgetError::Invalid)
        ));
    }
    headers.insert(APPROVAL_WAIT, "80".parse().unwrap());
    headers.append(APPROVAL_WAIT, "80".parse().unwrap());
    assert!(matches!(
        WriteBudget::plan(&headers, received_at),
        Err(BudgetError::Invalid)
    ));
    let budget = WriteBudget::plan(&HeaderMap::new(), received_at).unwrap();
    let mut request =
        reqwest::Request::new(Method::POST, "http://fixture.invalid/".parse().unwrap());
    tokio::time::advance(Duration::from_secs(12)).await;
    budget.prepare(&mut request).unwrap();
    assert_eq!(request.timeout().copied(), Some(Duration::from_secs(88)));
    tokio::time::advance(Duration::from_secs(8)).await;
    assert!(matches!(
        budget.prepare(&mut request),
        Err(BudgetError::Exhausted)
    ));
}

#[tokio::test]
async fn github_write_budget_prevents_invalid_or_slow_writes_before_dispatch() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (tx, mut calls) = mpsc::unbounded_channel();
    let upstream = tokio::spawn(async move {
        let app = Router::new().fallback(any(move |request: Request| {
            let tx = tx.clone();
            async move {
                tx.send((request.method().clone(), request.headers().clone()))
                    .unwrap();
                if request.method() == Method::GET {
                    return Json(json!({"permissions":{"push":true}})).into_response();
                }
                (
                    StatusCode::FORBIDDEN,
                    Json(json!({"message":"fixture refusal"})),
                )
                    .into_response()
            }
        }));
        axum::serve(listener, app).await.unwrap();
    });
    let holder = CredentialHolder::new();
    holder
        .install(&CredentialFrame {
            operation_id: "fixture-operation".into(),
            value: "scoped-fixture".into(),
            custody_generation: Some(7),
            github_route: None,
        })
        .await
        .unwrap();
    let proxy = crate::upstream::router(
        TargetBase::parse(&format!("http://{address}")).unwrap(),
        holder,
        None,
    );
    let request = |method, seconds| {
        Request::builder()
            .method(method)
            .uri("/api/v1/proxy/s/api-github/repos/example/project")
            .header(APPROVAL_WAIT, seconds)
    };
    let invalid = proxy
        .clone()
        .oneshot(request(Method::POST, "9").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
    let problem: Value =
        serde_json::from_slice(&to_bytes(invalid.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(problem["code"], "github_proxy_invalid_approval_budget");
    assert_eq!(problem["credential_generation"], 7);
    assert!(problem["upstream_http_status"].is_null());
    let slow_body =
        Body::from_stream(futures_util::stream::pending::<Result<Bytes, std::io::Error>>());
    tokio::time::pause();
    let slow = proxy
        .clone()
        .oneshot(request(Method::POST, "10").body(slow_body).unwrap())
        .await
        .unwrap();
    tokio::time::resume();
    assert_eq!(slow.status(), StatusCode::REQUEST_TIMEOUT);
    let problem: Value =
        serde_json::from_slice(&to_bytes(slow.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(problem["code"], "github_proxy_write_budget_exhausted");
    assert!(calls.try_recv().is_err());

    let read = proxy
        .clone()
        .oneshot(request(Method::GET, "9").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(read.status(), StatusCode::OK);
    let (method, headers) = calls.try_recv().unwrap();
    assert_eq!(method, Method::GET);
    assert_eq!(headers[APPROVAL_WAIT], "9");

    let refusal = proxy
        .oneshot(request(Method::POST, "010").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(refusal.status(), StatusCode::FORBIDDEN);
    let (method, headers) = calls.try_recv().unwrap();
    assert_eq!(method, Method::POST);
    assert_eq!(headers[APPROVAL_WAIT], "10");
    assert!(calls.try_recv().is_err());
    upstream.abort();
}
