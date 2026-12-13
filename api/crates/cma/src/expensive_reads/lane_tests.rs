use super::*;

const USAGE: &str = "/api/v1/agents/{id}/usage";
const VIEW: &str = "/api/v1/usage/metrics/view";

#[tokio::test(start_paused = true)]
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
    for (url, retry, slots) in [
        ("/api/v1/agents/a/usage", "1", OBSERVATIONS),
        (VIEW, "2", REPORTS),
        (URL, "1", 2),
    ] {
        for _ in 0..slots {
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
    assert_eq!(budget.observations.available_permits(), OBSERVATIONS);
    assert_eq!(budget.slots.available_permits(), CONCURRENT_READS);
    assert_eq!(budget.reports.available_permits(), REPORTS);
}

#[tokio::test(start_paused = true)]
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
        let _held = budget
            .reports
            .clone()
            .try_acquire_many_owned(REPORTS as u32)
            .unwrap();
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
    let _held = budget
        .reports
        .clone()
        .try_acquire_many_owned(REPORTS as u32)
        .unwrap();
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
    assert_eq!(budget.reports.available_permits(), REPORTS - 1);
    assert_eq!(budget.slots.available_permits(), 2);
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert_eq!(budget.reports.available_permits(), REPORTS);
    let started = tokio::time::Instant::now();
    assert_eq!(
        request(&router, Method::GET, VIEW).await.status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(started.elapsed(), Duration::from_secs(5));
    assert_eq!(budget.reports.available_permits(), REPORTS);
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
    assert_eq!(budget.reports.available_permits(), REPORTS);
    let router = protected(
        Router::new().route(VIEW, get(|| async { "descriptor" })),
        budget.clone(),
    );
    let body = request(&router, Method::GET, VIEW).await.into_body();
    let bytes = to_bytes(body, 1024).await.unwrap();
    assert_eq!(budget.reports.available_permits(), REPORTS - 1);
    assert_eq!(budget.observations.available_permits(), OBSERVATIONS);
    assert_eq!(budget.slots.available_permits(), 2);
    drop(bytes);
    assert_eq!(budget.reports.available_permits(), REPORTS);
}

const FILE_CONTENT: &str = "/api/v1/agents/{id}/files/content";
const SMALL_FILE: &str = "/api/v1/agents/a/files/content?path=notes%2Fone.txt&max_bytes=1024";
const WEB_FILE: &str = "/api/v1/agents/a/files/content?path=notes%2Fone.txt&max_bytes=1048576";

fn preview_limit(uri: &str) -> usize {
    crate::expensive_reads::lanes::small_file_read(&uri.parse().unwrap())
        .unwrap()
        .1
}

#[test]
fn charged_preview_bytes_cover_maximum_escaped_file_and_content() {
    use base64::Engine as _;
    let part = "\u{1}".repeat(254);
    let path = format!("{part}/{part}/{part}/{part}/{}", "\u{1}".repeat(4));
    assert_eq!(path.len(), 1024);
    assert!(layer3_adapter::valid_agent_file_path(&path));
    for (uri, size) in [(SMALL_FILE, 1024), (WEB_FILE, 1024 * 1024)] {
        let body = serde_json::json!({
            "path": path,
            "size_bytes": u64::MAX,
            "sha256": "f".repeat(64),
            "content_base64": base64::engine::general_purpose::STANDARD.encode(vec![255u8; size]),
        });
        assert!(serde_json::to_vec(&body).unwrap().len() <= preview_limit(uri));
    }
    assert!(preview_limit(SMALL_FILE) <= 8192);
    assert!(preview_limit(WEB_FILE) * PREVIEWS <= 11 * 1024 * 1024);
}

#[tokio::test(start_paused = true)]
async fn web_preview_caps_chunked_responses_and_returns_failed_permits() {
    let budget = ReadBudget::new(true);
    let _bulk = budget.slots.clone().try_acquire_many_owned(2).unwrap();
    let limit = preview_limit(WEB_FILE);
    for extra in [1, 0] {
        let router = protected(
            Router::new().route(
                FILE_CONTENT,
                get(move || async move {
                    Body::from_stream(stream::iter([
                        Ok::<_, Infallible>(vec![0; limit]),
                        Ok(vec![1; extra]),
                    ]))
                }),
            ),
            budget.clone(),
        );
        let response = request(&router, Method::GET, WEB_FILE).await;
        if extra == 0 {
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(
                to_bytes(response.into_body(), limit).await.unwrap().len(),
                limit
            );
        } else {
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
            let bytes = to_bytes(response.into_body(), 2048).await.unwrap();
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["code"],
                "request_budget_unavailable"
            );
        }
        assert_eq!(budget.previews.available_permits(), PREVIEWS);
    }
}

#[tokio::test(start_paused = true)]
async fn changing_relay_capacity_does_not_requeue_an_older_preview() {
    let mut limits = ConcurrencySettings {
        file_preview_concurrency: Some(1),
        ..Default::default()
    };
    let (settings, receiver) = tokio::sync::watch::channel((1, limits));
    let budget = ReadBudget::new(true).with_concurrency(receiver);
    let held = budget.preview_permit().await.unwrap();
    let mut earlier = Box::pin(budget.preview_permit());
    assert!(futures_util::poll!(&mut earlier).is_pending());
    limits.ordinary_relay_requests = Some(64);
    settings.send_replace((2, limits));
    let mut later = Box::pin(budget.preview_permit());
    assert!(futures_util::poll!(&mut later).is_pending());
    drop(held);
    let first = futures_util::poll!(&mut earlier);
    assert!(first.is_ready(), "unrelated settings lost the first slot");
    assert!(futures_util::poll!(&mut later).is_pending());
    drop(first);
    assert!(later.await.is_some());
}

#[tokio::test(start_paused = true)]
async fn preview_limit_changes_wake_waiters_without_revoking_retained_bytes() {
    let limit = |max| ConcurrencySettings {
        file_preview_concurrency: max,
        ..Default::default()
    };
    let (settings, receiver) = tokio::sync::watch::channel((1, limit(Some(3))));
    let budget = ReadBudget::new(true).with_concurrency(receiver);
    let router = protected(
        Router::new()
            .route(FILE_CONTENT, get(|| async { "file" }))
            .route(USAGE, get(|| async { "usage" })),
        budget.clone(),
    );
    let read = || request(&router, Method::GET, WEB_FILE);
    let mut held = Vec::new();
    for _ in 0..3 {
        held.push(to_bytes(read().await.into_body(), 4).await.unwrap());
    }
    let mut pending = Box::pin(read());
    assert!(futures_util::poll!(&mut pending).is_pending());
    settings.send_replace((2, limit(Some(1))));
    held.truncate(1);
    assert!(futures_util::poll!(&mut pending).is_pending());
    assert_eq!(held[0], "file");
    assert_eq!(
        request(&router, Method::GET, "/api/v1/agents/a/usage")
            .await
            .status(),
        StatusCode::OK
    );
    settings.send_replace((3, limit(Some(2))));
    let second = pending.await;
    assert_eq!(second.status(), StatusCode::OK);
    assert_eq!(read().await.status(), StatusCode::TOO_MANY_REQUESTS);
    settings.send_replace((4, limit(None)));
    for _ in 2..PREVIEWS {
        held.push(to_bytes(read().await.into_body(), 4).await.unwrap());
    }
    assert_eq!(budget.previews.available_permits(), 0);
    drop((held, second));
    assert_eq!(budget.previews.available_permits(), PREVIEWS);
    settings.send_replace((5, limit(Some(1))));
    drop(settings);
    let _held = read().await;
    assert_eq!(read().await.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test(start_paused = true)]
async fn a_hundred_previews_share_one_lightweight_payload_budget() {
    let budget = ReadBudget::new(true);
    let _bulk = budget.slots.clone().try_acquire_many_owned(2).unwrap();
    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let inside = active.clone();
    let high = peak.clone();
    let router = protected(
        Router::new()
            .route(
                FILE_CONTENT,
                get(move || {
                    let active = inside.clone();
                    let peak = high.clone();
                    async move {
                        let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                        peak.fetch_max(now, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(10)).await;
                        active.fetch_sub(1, Ordering::SeqCst);
                        "preview"
                    }
                }),
            )
            .route(USAGE, get(|| async { "usage" })),
        budget.clone(),
    );
    let previews = futures_util::future::join_all((0..100).map(|_| async {
        let response = request(&router, Method::GET, WEB_FILE).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(to_bytes(response.into_body(), 7).await.unwrap(), "preview");
    }));
    tokio::pin!(previews);
    assert!(futures_util::poll!(&mut previews).is_pending());
    let usage = request(&router, Method::GET, "/api/v1/agents/a/usage").await;
    assert_eq!(usage.status(), StatusCode::OK);
    previews.await;
    assert_eq!(peak.load(Ordering::SeqCst), PREVIEWS);
    assert_eq!(active.load(Ordering::SeqCst), 0);
    assert_eq!(budget.previews.available_permits(), PREVIEWS);
}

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
                        .get::<layer1_public::rest::AgentFileQuery>()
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
        "a bounded file can use preview capacity"
    );
    let bytes = to_bytes(file.into_body(), 4).await.unwrap();
    let held = bytes.slice(1..);
    drop(bytes);
    assert_eq!(held, "ile");
    let mut during = Vec::new();
    for _ in 1..PREVIEWS {
        let response = request(&router, Method::GET, SMALL_FILE).await;
        assert_eq!(response.status(), StatusCode::OK);
        during.push(response);
    }
    let stalled = Instant::now();
    assert_eq!(
        request(&router, Method::GET, SMALL_FILE).await.status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(stalled.elapsed(), Duration::from_secs(4));
    let usage = request(&router, Method::GET, "/api/v1/agents/a/usage").await;
    assert_eq!(
        usage.status(),
        StatusCode::OK,
        "observations stay available while file bytes are held"
    );
    drop(held);
    assert_eq!(
        request(&router, Method::HEAD, SMALL_FILE).await.status(),
        StatusCode::OK,
        "dropping one held slice frees one preview while usage is active"
    );
    drop(during);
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
async fn only_explicit_bounded_preview_queries_use_small_reads_and_always_cap_the_body() {
    let budget = ReadBudget::new(true);
    let router = protected(
        Router::new()
            .route(
                FILE_CONTENT,
                get(|| async {
                    Body::from_stream(stream::iter([
                        Ok::<_, Infallible>(vec![0; preview_limit(SMALL_FILE)]),
                        Ok(vec![1]),
                    ]))
                }),
            )
            .route(HISTORY, get(|| async { "history" })),
        budget.clone(),
    );
    let bulk = budget.slots.clone().try_acquire_many_owned(2).unwrap();
    for query in [
        "path=file",
        "max_bytes=1",
        "path=file&max_bytes=0",
        "path=file&max_bytes=1048577",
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
    assert_eq!(
        request(
            &router,
            Method::GET,
            &format!("{URL}?path=file&max_bytes=1")
        )
        .await
        .status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    let denied = request(&router, Method::GET, SMALL_FILE).await;
    assert_eq!(
        denied.status(),
        StatusCode::SERVICE_UNAVAILABLE,
        "small file chunks must fit the charged byte budget"
    );
    let body = to_bytes(denied.into_body(), 2048).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&body).unwrap()["code"],
        "request_budget_unavailable"
    );
    drop(bulk);
    let normal = request(&router, Method::GET, SMALL_FILE).await;
    assert_eq!(normal.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test(start_paused = true)]
async fn cancelling_a_small_file_body_returns_its_permit_and_preserves_denials() {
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
    let mut pending = Box::pin(request(&router, Method::GET, WEB_FILE));
    assert!(futures_util::poll!(&mut pending).is_pending());
    assert_eq!(
        budget.previews.available_permits(),
        PREVIEWS - 1,
        "only one slot is charged while the file body is pending"
    );
    drop(pending);
    assert_eq!(budget.previews.available_permits(), PREVIEWS);

    let denied = protected(
        Router::new().route(
            FILE_CONTENT,
            get(|| async { (StatusCode::FORBIDDEN, "denied") }),
        ),
        budget,
    );
    let response = request(&denied, Method::GET, WEB_FILE).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(to_bytes(response.into_body(), 6).await.unwrap(), "denied");
}
