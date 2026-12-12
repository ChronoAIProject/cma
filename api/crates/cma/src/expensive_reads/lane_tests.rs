use super::*;

const USAGE: &str = "/api/v1/agents/{id}/usage";
const VIEW: &str = "/api/v1/usage/metrics/view";

#[tokio::test]
async fn small_observations_and_reports_cannot_starve_history_or_each_other() {
    let budget = ReadBudget::new(false);
    let router = protected(
        Router::new()
            .route(HISTORY, get(|| async { "history" }))
            .route(USAGE, get(|| async { "usage" }))
            .route(VIEW, get(|| async { "view" })),
        budget.clone(),
    );
    let mut held = Vec::new();
    for (url, retry) in [("/api/v1/agents/a/usage", "1"), (VIEW, "2"), (URL, "1")] {
        for _ in 0..2 {
            let response = request(&router, Method::GET, url).await;
            assert_eq!(response.status(), StatusCode::OK);
            held.push(response);
        }
        let refused = request(&router, Method::GET, url).await;
        assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(refused.headers()[header::RETRY_AFTER], retry);
        assert_eq!(refused.headers()[header::CACHE_CONTROL], "no-store");
        let body = to_bytes(refused.into_body(), 2048).await.unwrap();
        let problem: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(problem["code"], "buffered_read_capacity_exhausted");
    }
    drop(held);
    for slot in [&budget.slots, &budget.observations, &budget.reports] {
        assert_eq!(slot.available_permits(), 2);
    }
}

#[tokio::test]
async fn exact_descriptor_templates_preserve_projection_and_mutation_contracts() {
    for (template, url) in [
        (VIEW, VIEW),
        (
            "/api/v1/admin/usage/metrics/view",
            "/api/v1/admin/usage/metrics/view",
        ),
        (
            "/api/v1/usage/metrics/reports/{report}",
            "/api/v1/usage/metrics/reports/r",
        ),
        (
            "/api/v1/admin/usage/metrics/reports/{report}",
            "/api/v1/admin/usage/metrics/reports/r",
        ),
    ] {
        let budget = ReadBudget::new(false);
        let _held = budget.reports.clone().try_acquire_many_owned(2).unwrap();
        let router = protected(
            Router::new().route(
                template,
                get(|| async { "ok" }).post(|| async { "created" }),
            ),
            budget,
        );
        for method in [Method::GET, Method::HEAD] {
            assert_eq!(
                request(&router, method, url).await.status(),
                StatusCode::TOO_MANY_REQUESTS
            );
        }
        assert_eq!(
            request(&router, Method::POST, url).await.status(),
            StatusCode::OK
        );
    }
    let budget = ReadBudget::new(false);
    let _held = budget.reports.clone().try_acquire_many_owned(2).unwrap();
    for suffix in [
        "series",
        "sandboxes",
        "owners",
        "owner-allocations",
        "sandboxes/{sandbox}",
    ] {
        let template = format!("/api/v1/admin/usage/metrics/reports/{{report}}/{suffix}");
        let url = template.replace("{report}", "r").replace("{sandbox}", "s");
        let router = protected(
            Router::new().route(&template, get(|| async { vec![0_u8; 1024 * 1024 + 1] })),
            budget.clone(),
        );
        assert_eq!(
            request(&router, Method::GET, &url).await.status(),
            StatusCode::OK
        );
    }
}

#[tokio::test]
async fn small_lanes_enforce_bytes_and_preserve_downstream_denials() {
    for (template, url, cap) in [
        (USAGE, "/api/v1/agents/a/usage", Lane::Observation.bytes()),
        (VIEW, VIEW, Lane::Report.bytes()),
    ] {
        let budget = ReadBudget::new(false);
        for (bytes, expected) in [
            (cap, StatusCode::OK),
            (cap + 1, StatusCode::SERVICE_UNAVAILABLE),
        ] {
            let router = protected(
                Router::new().route(template, get(move || async move { vec![0_u8; bytes] })),
                budget.clone(),
            );
            assert_eq!(request(&router, Method::GET, url).await.status(), expected);
        }
        let router = protected(
            Router::new().route(template, get(|| async { StatusCode::FORBIDDEN })),
            budget,
        );
        assert_eq!(
            request(&router, Method::GET, url).await.status(),
            StatusCode::FORBIDDEN
        );
    }
}

#[tokio::test(start_paused = true)]
async fn report_deadline_and_cancellation_return_only_their_lane_capacity() {
    let budget = ReadBudget::new(true);
    let entered = Arc::new(tokio::sync::Notify::new());
    let observer = entered.clone();
    let router = protected(
        Router::new().route(
            VIEW,
            get(move || {
                let entered = observer.clone();
                async move {
                    entered.notify_one();
                    std::future::pending::<&'static str>().await
                }
            }),
        ),
        budget.clone(),
    );
    let pending = router.clone();
    let task = tokio::spawn(async move { request(&pending, Method::GET, VIEW).await });
    entered.notified().await;
    assert_eq!(budget.reports.available_permits(), 1);
    assert_eq!(budget.slots.available_permits(), 2);
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert_eq!(budget.reports.available_permits(), 2);
    let started = tokio::time::Instant::now();
    assert_eq!(
        request(&router, Method::GET, VIEW).await.status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(started.elapsed(), Duration::from_secs(5));
    assert_eq!(budget.reports.available_permits(), 2);
}

#[tokio::test(start_paused = true)]
async fn small_lane_body_deadline_and_retained_frames_keep_independent_ownership() {
    let budget = ReadBudget::new(true);
    let streaming = protected(
        Router::new().route(
            VIEW,
            get(|| async {
                Body::from_stream(stream::pending::<Result<&'static str, Infallible>>())
            }),
        ),
        budget.clone(),
    );
    let started = tokio::time::Instant::now();
    assert_eq!(
        request(&streaming, Method::GET, VIEW).await.status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(started.elapsed(), Duration::from_secs(5));
    assert_eq!(budget.reports.available_permits(), 2);
    let router = protected(
        Router::new().route(VIEW, get(|| async { "descriptor" })),
        budget.clone(),
    );
    let body = request(&router, Method::GET, VIEW).await.into_body();
    let bytes = to_bytes(body, 1024).await.unwrap();
    assert_eq!(budget.reports.available_permits(), 1);
    assert_eq!(budget.observations.available_permits(), 2);
    assert_eq!(budget.slots.available_permits(), 2);
    drop(bytes);
    assert_eq!(budget.reports.available_permits(), 2);
}

const FILE_CONTENT: &str = "/api/v1/agents/{id}/files/content";
const SMALL_FILE: &str = "/api/v1/agents/a/files/content?path=notes%2Fone.txt&max_bytes=1024";

#[tokio::test(start_paused = true)]
async fn bounded_file_read_can_finish_with_both_bulk_frames_held() {
    let budget = ReadBudget::new(true);
    let router = protected(
        Router::new()
            .route(HISTORY, get(|| async { "download" }))
            .route(
                FILE_CONTENT,
                get(|request: Request| async move {
                    assert!(request
                        .extensions()
                        .get::<layer1_public::rest::BorrowedFileReadSlot>()
                        .is_some());
                    "file"
                }),
            )
            .route(USAGE, get(|| async { "usage" })),
        budget.clone(),
    );
    let mut bulk = Vec::new();
    for _ in 0..2 {
        let response = request(&router, Method::GET, URL).await;
        bulk.push(to_bytes(response.into_body(), 8).await.unwrap());
    }

    let file = request(&router, Method::GET, SMALL_FILE).await;
    assert_eq!(
        file.status(),
        StatusCode::OK,
        "a bounded file can use idle observation capacity"
    );
    let bytes = to_bytes(file.into_body(), 4).await.unwrap();
    let held = bytes.slice(1..);
    drop(bytes);
    assert_eq!(held, "ile");
    assert_eq!(
        request(&router, Method::GET, SMALL_FILE).await.status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    let usage = request(&router, Method::GET, "/api/v1/agents/a/usage").await;
    assert_eq!(
        usage.status(),
        StatusCode::OK,
        "one observation stays available while file bytes are held"
    );
    drop(held);
    assert_eq!(
        request(&router, Method::HEAD, SMALL_FILE).await.status(),
        StatusCode::TOO_MANY_REQUESTS,
        "a file cannot borrow while an observation is active"
    );
    drop(usage);
    assert_eq!(
        request(&router, Method::HEAD, SMALL_FILE).await.status(),
        StatusCode::OK
    );
    assert_eq!(budget.slots.available_permits(), 0);
    drop(bulk);
    assert_eq!(budget.slots.available_permits(), 2);
}

#[tokio::test(start_paused = true)]
async fn only_explicit_bounded_file_queries_borrow_and_the_collected_body_is_capped() {
    let budget = ReadBudget::new(true);
    let router = protected(
        Router::new()
            .route(
                FILE_CONTENT,
                get(|| async {
                    Body::from_stream(stream::iter([
                        Ok::<_, Infallible>(vec![0; 64 * 1024]),
                        Ok(vec![1]),
                    ]))
                }),
            )
            .route("/api/v1/agents/{id}/events", get(|| async { "events" }))
            .route(
                "/api/v1/agents/{id}/transcript",
                get(|| async { "transcript" }),
            ),
        budget.clone(),
    );
    let bulk = budget.slots.clone().try_acquire_many_owned(2).unwrap();
    for query in [
        "path=file",
        "max_bytes=1",
        "path=file&max_bytes=0",
        "path=file&max_bytes=1025",
        "path=file&max_bytes=x",
        "path=%2Fabsolute&max_bytes=1",
        "path=../escape&max_bytes=1",
        "path=file&max_bytes=1024&max_bytes=1",
        "path=file&max_bytes=1&extra=1",
    ] {
        let url = format!("/api/v1/agents/a/files/content?{query}");
        assert_eq!(
            request(&router, Method::GET, &url).await.status(),
            StatusCode::TOO_MANY_REQUESTS,
            "{query}"
        );
    }
    for suffix in ["events", "transcript"] {
        let url = format!("/api/v1/agents/a/{suffix}?path=file&max_bytes=1");
        assert_eq!(
            request(&router, Method::GET, &url).await.status(),
            StatusCode::TOO_MANY_REQUESTS
        );
    }
    let denied = request(&router, Method::GET, SMALL_FILE).await;
    assert_eq!(
        denied.status(),
        StatusCode::SERVICE_UNAVAILABLE,
        "borrowed chunks share the observation byte ceiling"
    );
    let body = to_bytes(denied.into_body(), 2048).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&body).unwrap()["code"],
        "request_budget_unavailable"
    );
    drop(bulk);
    let normal = request(&router, Method::GET, SMALL_FILE).await;
    assert_eq!(
        to_bytes(normal.into_body(), 65537).await.unwrap().len(),
        65537
    );
}

#[tokio::test(start_paused = true)]
async fn cancelling_a_borrowed_file_body_returns_its_permit_and_preserves_denials() {
    let budget = ReadBudget::new(true);
    let router = protected(
        Router::new().route(
            FILE_CONTENT,
            get(|| async {
                Body::from_stream(stream::pending::<Result<&'static str, Infallible>>())
            }),
        ),
        budget.clone(),
    );
    let _bulk = budget.slots.clone().try_acquire_many_owned(2).unwrap();
    let mut pending = Box::pin(request(&router, Method::GET, SMALL_FILE));
    assert!(futures_util::poll!(&mut pending).is_pending());
    assert_eq!(
        budget.observations.available_permits(),
        1,
        "only one slot is charged while the file body is pending"
    );
    drop(pending);
    assert_eq!(budget.observations.available_permits(), 2);

    let denied = protected(
        Router::new().route(
            FILE_CONTENT,
            get(|| async { (StatusCode::FORBIDDEN, "denied") }),
        ),
        budget,
    );
    let response = request(&denied, Method::GET, SMALL_FILE).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(to_bytes(response.into_body(), 6).await.unwrap(), "denied");
}
