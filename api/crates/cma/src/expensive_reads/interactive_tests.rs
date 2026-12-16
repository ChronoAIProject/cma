use super::*;
use futures_util::future::join_all;

const TRANSCRIPT: &str = "/api/v1/agents/{id}/transcript";
const CHAT: &str = "/api/v1/agents/a/transcript";

#[tokio::test(start_paused = true)]
async fn a_hundred_users_can_read_while_small_queues_keep_moving() {
    use layer1_public::AuthenticatedSubject;
    use layer2_core::SubjectId;

    let budget = ReadBudget::new(true);
    for route in ["usage", "resources", "files/tree", "artifacts"] {
        let template = format!("/api/v1/agents/{{id}}/{route}");
        let router = protected(
            Router::new().route(
                &template,
                get(
                    |axum::Extension(user): axum::Extension<AuthenticatedSubject>| async move {
                        tokio::time::sleep(Duration::from_millis(500)).await;
                        user.subject().as_str().to_owned()
                    },
                ),
            ),
            budget.clone(),
        );
        let started = Instant::now();
        let results = join_all((0..100).map(|i| {
            let app = router.clone();
            async move {
                let user = format!("reader-{i}");
                let request = Request::builder()
                    .uri(format!("/api/v1/agents/{i}/{route}"))
                    .extension(AuthenticatedSubject(SubjectId::new(&user)))
                    .body(Body::empty())
                    .unwrap();
                let response = app.oneshot(request).await.unwrap();
                response.status() == StatusCode::OK
                    && to_bytes(response.into_body(), 32).await.unwrap() == user
            }
        }))
        .await;
        assert_eq!(results.iter().filter(|&&ok| ok).count(), 100, "{route}");
        assert_eq!(started.elapsed(), Duration::from_millis(3500));
        assert_eq!(budget.observations.available_permits(), OBSERVATIONS);
        assert_eq!(budget.metadata.available_permits(), OBSERVATIONS);
    }
}

#[tokio::test(start_paused = true)]
async fn unrelated_read_progress_does_not_extend_a_stalled_queue() {
    let budget = ReadBudget::new(false);
    let _held = budget
        .observations
        .clone()
        .acquire_many_owned(OBSERVATIONS as u32)
        .await
        .unwrap();
    let deadline = Instant::now() + READ_TIMEOUT;
    let start = Instant::now();
    let other = async {
        for _ in 0..4 {
            let metadata = budget
                .metadata
                .clone()
                .acquire_many_owned(OBSERVATIONS as u32)
                .await
                .unwrap();
            let release = async {
                tokio::time::sleep(Duration::from_millis(400)).await;
                drop(metadata);
            };
            let (read, ()) = tokio::join!(budget.acquire(Lane::Metadata, deadline, false), release);
            assert!(read.is_some());
        }
    };
    let (read, ()) = tokio::join!(budget.acquire(Lane::Observation, deadline, false), other);
    assert!(read.is_none());
    assert_eq!(start.elapsed(), ADMISSION_WAIT);
}

#[tokio::test(start_paused = true)]
async fn preview_readers_keep_their_place_while_other_users_make_progress() {
    use layer1_public::AuthenticatedSubject;
    use layer2_core::SubjectId;

    let budget = ReadBudget::new(false);
    let router = protected(
        Router::new().route(
            "/api/v1/agents/{id}/files/content",
            get(
                |axum::Extension(subject): axum::Extension<AuthenticatedSubject>| async move {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    subject.subject().as_str().to_owned()
                },
            ),
        ),
        budget.clone(),
    );
    let start = Instant::now();
    let results = join_all((0..100).map(|index| {
        let app = router.clone();
        async move {
            let user = format!("reader-{index}");
            let request = Request::builder()
                .uri(format!(
                    "/api/v1/agents/{index}/files/content?path=a&max_bytes=1048576"
                ))
                .extension(AuthenticatedSubject(SubjectId::new(&user)))
                .body(Body::empty())
                .unwrap();
            let response = app.oneshot(request).await.unwrap();
            if response.status() != StatusCode::OK {
                return false;
            }
            assert_eq!(to_bytes(response.into_body(), 32).await.unwrap(), user);
            true
        }
    }))
    .await;
    assert_eq!(results.iter().filter(|&&ok| ok).count(), 100);
    assert!(start.elapsed() <= Duration::from_secs(7));
    assert_eq!(budget.previews.available_permits(), PREVIEWS);
}

#[tokio::test(start_paused = true)]
async fn a_hundred_conversations_can_read_together_when_the_store_is_slow() {
    let budget = ReadBudget::new(true);
    let read = |axum::extract::Path(id): axum::extract::Path<String>| async move {
        tokio::time::sleep(ADMISSION_WAIT + Duration::from_secs(1)).await;
        id
    };
    let router = protected(
        Router::new()
            .route(TRANSCRIPT, get(read))
            .route("/api/v1/agents/{id}/events", get(read)),
        budget.clone(),
    );
    join_all((0..100).map(|i| {
        let app = &router;
        async move {
            let route = if i % 2 == 0 { "transcript" } else { "events" };
            let url = format!("/api/v1/agents/{i}/{route}");
            let response = request(app, Method::GET, &url).await;
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(
                to_bytes(response.into_body(), 32).await.unwrap(),
                i.to_string()
            );
        }
    }))
    .await;
    assert_eq!(budget.conversations.available_permits(), CONVERSATION_READS);
    assert_eq!(
        budget.conversation_bytes.available_permits(),
        CONVERSATION_BYTES
    );
}

#[tokio::test(start_paused = true)]
async fn a_hundred_readers_make_progress_without_expanding_download_or_preview_limits() {
    let budget = ReadBudget::new(true);
    for (route, query, seconds) in [
        (HISTORY, "", 13),
        ("/api/v1/agents/{id}/files/download", "", 13),
        (
            "/api/v1/agents/{id}/files/content",
            "?path=file&max_bytes=1024",
            4,
        ),
        ("/api/v1/agents/{id}/files/tree", "", 2),
        ("/api/v1/agents/{id}/artifacts", "", 2),
        ("/api/v1/documents/{id}/comments", "", 2),
        ("/api/v1/admin/usage/metrics/reports/{report}", "", 2),
    ] {
        let router = protected(Router::new().route(route, get(read)), budget.clone());
        let held = (seconds == 2).then(|| budget.slots.clone().try_acquire_many_owned(2).unwrap());
        let start = Instant::now();
        let app = &router;
        join_all((0..100).map(|i| async move {
            let id = format!("reader-{i}");
            let url = route.replace("{id}", &id).replace("{report}", &id) + query;
            let reply = request(app, Method::GET, &url).await;
            assert_eq!(reply.status(), StatusCode::OK, "{url}");
            assert_eq!(to_bytes(reply.into_body(), 32).await.unwrap(), id);
        }))
        .await;
        assert!(start.elapsed() <= Duration::from_secs(seconds));
        drop(held);
        assert_eq!(budget.slots.available_permits(), CONCURRENT_READS);
        assert_eq!(budget.previews.available_permits(), PREVIEWS);
        assert_eq!(budget.reports.available_permits(), REPORTS);
    }
}

#[tokio::test(start_paused = true)]
async fn two_full_descriptors_still_exhaust_the_original_two_mib_budget() {
    let budget = ReadBudget::new(true);
    let view = "/api/v1/usage/metrics/view";
    let router = protected(
        Router::new().route(view, get(|| async { vec![0_u8; Lane::Report.bytes()] })),
        budget.clone(),
    );
    let fetch = || request(&router, Method::GET, view);
    let first = fetch().await;
    let second = fetch().await;
    assert_eq!(first.status(), StatusCode::OK);
    assert_eq!(second.status(), StatusCode::OK);
    assert_eq!(budget.reports.available_permits(), 0);
    assert_eq!(fetch().await.status(), StatusCode::TOO_MANY_REQUESTS);
    drop((first, second));
    assert_eq!(budget.reports.available_permits(), REPORTS);
}

async fn read(agent: axum::extract::Path<String>) -> String {
    tokio::time::sleep(Duration::from_millis(250)).await;
    agent.0
}

#[tokio::test(start_paused = true)]
async fn stalled_downloads_do_not_block_one_hundred_agents_or_stop() {
    let budget = ReadBudget::new(true);
    let router = protected(
        Router::new()
            .route(
                HISTORY,
                get(|| async {
                    Body::from_stream(stream::pending::<Result<&'static str, Infallible>>())
                }),
            )
            .route(TRANSCRIPT, get(read))
            .route("/api/v1/agents/{id}/events", get(read))
            .route("/api/v1/agents/{id}/usage", get(read))
            .route(
                "/api/v1/agents/{id}/stop",
                axum::routing::post(|| async { StatusCode::ACCEPTED }),
            ),
        budget.clone(),
    );
    let mut downloads = ["/api/v1/agents/x/history", "/api/v1/agents/y/history"]
        .map(|url| Box::pin(request(&router, Method::GET, url)));
    for pending in &mut downloads {
        assert!(futures_util::poll!(pending).is_pending());
    }
    assert_eq!(budget.slots.available_permits(), 0);
    let started = Instant::now();
    let app = &router;
    let mut reads = Box::pin(join_all((0..100).map(|id| async move {
        join_all(["transcript", "events", "usage"].map(|kind| async move {
            let agent = format!("agent-{id}");
            let url = format!("/api/v1/agents/{agent}/{kind}");
            let response = request(app, Method::GET, &url).await;
            assert_eq!(response.status(), StatusCode::OK, "{url}");
            assert_eq!(to_bytes(response.into_body(), 32).await.unwrap(), agent);
        }))
        .await;
    })));
    assert!(futures_util::poll!(&mut reads).is_pending());
    let stop = request(&router, Method::POST, "/api/v1/agents/a/stop").await;
    assert_eq!(stop.status(), StatusCode::ACCEPTED);
    assert_eq!(started.elapsed(), Duration::ZERO);
    reads.await;
    assert!(started.elapsed() <= Duration::from_secs(2));
    assert_eq!(budget.slots.available_permits(), 0);
    drop(downloads);
    assert_eq!(budget.slots.available_permits(), CONCURRENT_READS);
}

#[tokio::test(start_paused = true)]
async fn cancelling_queued_and_active_reads_returns_their_own_capacity() {
    let mut budget = ReadBudget::new(true);
    let settings = Arc::get_mut(&mut budget).unwrap();
    settings.interactive_waiters = Semaphore::new(1);
    settings.conversations = Arc::new(Semaphore::new(1));
    let router = protected(Router::new().route(TRANSCRIPT, get(read)), budget.clone());
    let fetch = || Box::pin(request(&router, Method::GET, CHAT));
    let mut in_flight = fetch();
    assert!(futures_util::poll!(&mut in_flight).is_pending());
    let mut waiting = fetch();
    assert!(futures_util::poll!(&mut waiting).is_pending());
    let now = Instant::now();
    assert_eq!(fetch().await.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(now.elapsed(), Duration::ZERO);
    assert_eq!(
        budget.conversation_bytes.available_permits(),
        CONVERSATION_BYTES - MIN_CONVERSATION_CHARGE
    );
    drop(waiting);
    assert_eq!(budget.interactive_waiters.available_permits(), 1);
    let mut next = fetch();
    assert!(futures_util::poll!(&mut next).is_pending());
    drop(in_flight);
    assert_eq!(
        budget.conversation_bytes.available_permits(),
        CONVERSATION_BYTES
    );
    assert_eq!(next.await.status(), StatusCode::OK);
    assert_eq!(budget.conversations.available_permits(), 1);
    assert_eq!(budget.interactive_waiters.available_permits(), 1);
}

#[tokio::test(start_paused = true)]
async fn streams_and_retained_slices_cannot_exceed_the_conversation_budget() {
    const SIZE: usize = MIN_CONVERSATION_CHARGE + 1;
    let mut budget = ReadBudget::new(true);
    let settings = Arc::get_mut(&mut budget).unwrap();
    settings.conversation_bytes = Arc::new(Semaphore::new(2 * SIZE));
    settings.response_bytes = SIZE;
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let router = protected(
        Router::new()
            .route(
                TRANSCRIPT,
                get(move || {
                    count.fetch_add(1, Ordering::SeqCst);
                    async { vec![1_u8; SIZE] }
                }),
            )
            .route(
                "/api/v1/agents/{id}/events",
                get(|| async {
                    Body::from_stream(stream::pending::<Result<&'static str, Infallible>>())
                }),
            ),
        budget.clone(),
    );
    let fetch = || request(&router, Method::GET, CHAT);
    let mut events = Box::pin(request(&router, Method::GET, "/api/v1/agents/b/events"));
    assert!(futures_util::poll!(&mut events).is_pending());
    assert_eq!(budget.conversation_bytes.available_permits(), SIZE);
    let bytes = to_bytes(fetch().await.into_body(), SIZE).await.unwrap();
    assert_eq!(bytes.len(), SIZE);
    let slice = bytes.slice(0..1);
    drop(bytes);
    assert_eq!(budget.conversations.available_permits(), CONVERSATION_READS);
    assert_eq!(budget.conversation_bytes.available_permits(), 0);
    assert_eq!(fetch().await.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    drop(events);
    assert_eq!(budget.conversation_bytes.available_permits(), SIZE);
    assert_eq!(fetch().await.status(), StatusCode::OK);
    drop(slice);
    assert_eq!(budget.conversation_bytes.available_permits(), 2 * SIZE);
}

#[tokio::test]
async fn a_full_budget_or_oversized_json_never_polls_the_encoder() {
    for (route, limit) in [
        (TRANSCRIPT, RESPONSE_BYTES),
        ("/api/v1/agents/{id}/files/tree", RESPONSE_BYTES),
        ("/api/v1/agents/{id}/artifacts", METADATA_BYTES),
        ("/api/v1/documents/{id}/comments", RESPONSE_BYTES),
    ] {
        for size in [MIN_CONVERSATION_CHARGE + 1, limit + 1] {
            let mut budget = ReadBudget::new(true);
            Arc::get_mut(&mut budget).unwrap().conversation_bytes =
                Arc::new(Semaphore::new(MIN_CONVERSATION_CHARGE));
            let router = protected(
                Router::new().route(
                    route,
                    get(move || async move {
                        let mut response =
                            Response::new(Body::from_stream(stream::poll_fn::<
                                Result<&'static str, Infallible>,
                                _,
                            >(|_| {
                                panic!("encoder polled without response memory");
                            })));
                        response.extensions_mut().insert(ConversationBytes(size));
                        response
                    }),
                ),
                budget.clone(),
            );
            let expected = if size > limit {
                StatusCode::SERVICE_UNAVAILABLE
            } else {
                StatusCode::TOO_MANY_REQUESTS
            };
            let url = route.replace("{id}", "a");
            assert_eq!(
                request(&router, Method::GET, &url).await.status(),
                expected,
                "{url}"
            );
            assert_eq!(
                budget.conversation_bytes.available_permits(),
                MIN_CONVERSATION_CHARGE
            );
        }
    }
}
