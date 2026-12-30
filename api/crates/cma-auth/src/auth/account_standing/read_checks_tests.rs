use super::*;
use axum::{body::Body, http::Request, routing::get, Router};
use tower::ServiceExt;

const PATHS: [&str; 7] = [
    "/api/v1/agents/agt_test",
    "/api/v1/account/quota",
    "/api/v2/agents/agt_test/events/head",
    "/api/v1/agents/agt_test/models",
    "/api/v1/agents/agt_test/settings",
    "/api/v2/agents/agt_test/events/snapshot",
    "/api/v2/agents/agt_test/queued-inputs",
];

fn router(subject: String, gate: Arc<ErasingSnapshot>) -> Router {
    let auth = AuthState::in_memory(
        crate::http_projection_fixture::PROJECTION,
        AuthMode::Trusted { subject },
        None,
    )
    .with_account_standing(gate);
    PATHS
        .into_iter()
        .fold(Router::new(), |app, path| {
            app.route(path, get(|| async { "ok" }).post(|| async { "write" }))
        })
        .layer(axum::middleware::from_fn_with_state(
            auth,
            crate::auth::attach_subject,
        ))
}

#[tokio::test(start_paused = true)]
async fn a_hundred_owners_can_open_seven_routes_with_slow_standing_reads() {
    #[derive(Default)]
    struct Slow(Mutex<BTreeMap<SubjectId, usize>>);
    #[async_trait::async_trait]
    impl SnapshotSource for Slow {
        async fn active_hashes(&self) -> Result<BTreeSet<String>, AccountDeletionError> {
            Ok(BTreeSet::new())
        }
        async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
            *self.0.lock().unwrap().entry(subject.clone()).or_default() += 1;
            tokio::time::sleep(Duration::from_millis(750)).await;
            Ok(false)
        }
    }
    let source = Arc::new(Slow::default());
    let gate = Arc::new(ErasingSnapshot::new(source.clone()));
    gate.refresh().await.unwrap();
    let requests = (0..100).flat_map(|owner| {
        let app = router(format!("owner-{owner}"), gate.clone());
        PATHS.map(|path| {
            app.clone()
                .oneshot(Request::get(path).body(Body::empty()).unwrap())
        })
    });
    let started = tokio::time::Instant::now();
    let replies = futures_util::future::join_all(requests).await;
    assert_eq!(replies.len(), 700);
    for reply in replies {
        assert_eq!(reply.unwrap().status(), 200);
    }
    assert!(started.elapsed() < POINT_READ_BUDGET);
    let reads = source.0.lock().unwrap();
    assert_eq!(reads.len(), 100);
    assert!(reads.values().all(|count| *count == 1));
}

#[tokio::test(start_paused = true)]
async fn a_request_after_remote_deletion_cannot_join_an_older_allow() {
    let (source, gate) = fixture(Ok(false), true);
    let app = router("owner".into(), gate);
    let get = || {
        app.clone()
            .oneshot(Request::get(PATHS[0]).body(Body::empty()).unwrap())
    };
    let first = tokio::spawn(get());
    source.entered.notified().await;
    *source.result.write().unwrap() = Ok(true);
    source.paused.store(false, Ordering::SeqCst);
    assert_eq!(get().await.unwrap().status(), 403);
    source.release.add_permits(1);
    assert_eq!(first.await.unwrap().unwrap().status(), 403);
    assert_eq!(source.point_reads.load(Ordering::SeqCst), 2);
}

#[tokio::test(start_paused = true)]
async fn writes_and_authoritative_checks_never_join_pending_read_requests() {
    let (source, gate) = fixture(Ok(false), false);
    let app = router("owner".into(), gate.clone());
    let request = |method| {
        app.clone().oneshot(
            Request::builder()
                .method(method)
                .uri(PATHS[0])
                .body(Body::empty())
                .unwrap(),
        )
    };
    let owner = SubjectId::new("owner");
    let (get, head, post, command) = tokio::join!(
        request("GET"),
        request("HEAD"),
        request("POST"),
        gate.authoritative(&owner)
    );
    for response in [get, head, post] {
        assert_eq!(response.unwrap().status(), 200);
    }
    assert_eq!(command, Ok(false));
    assert_eq!(source.point_reads.load(Ordering::SeqCst), 3);
}

#[tokio::test(start_paused = true)]
async fn each_caller_observes_a_local_denial_before_consuming_the_result() {
    let (source, gate) = fixture(Ok(false), false);
    let standing: Arc<dyn AccountStanding> = gate.clone();
    let checks = ReadChecks::default();
    let owner = SubjectId::new("owner");
    let mut first = Box::pin(checks.check(&standing, &owner));
    let mut second = Box::pin(checks.check(&standing, &owner));
    assert!(futures_util::poll!(&mut first).is_pending());
    assert!(futures_util::poll!(&mut second).is_pending());
    assert_eq!(first.await, Ok(false));
    gate.insert_local(&subject_hash(&owner));
    assert_eq!(second.await, Ok(true));
    assert_eq!(source.point_reads.load(Ordering::SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn a_failed_read_is_shared_only_with_pending_requests_for_that_owner() {
    let (source, gate) = fixture(Err(AccountDeletionError::Unavailable), true);
    let standing: Arc<dyn AccountStanding> = gate;
    let checks = ReadChecks::default();
    let owner = SubjectId::new("owner");
    let mut first = Box::pin(checks.check(&standing, &owner));
    let mut second = Box::pin(checks.check(&standing, &owner));
    assert!(futures_util::poll!(&mut first).is_pending());
    assert!(futures_util::poll!(&mut second).is_pending());
    tokio::time::advance(Duration::from_millis(10)).await;
    assert!(futures_util::poll!(&mut first).is_pending());
    source.paused.store(false, Ordering::SeqCst);
    *source.result.write().unwrap() = Ok(false);
    assert_eq!(
        checks.check(&standing, &SubjectId::new("other")).await,
        Ok(false)
    );
    source.release.add_permits(1);
    assert_eq!(first.await, Err(AccountDeletionError::Unavailable));
    assert_eq!(second.await, Err(AccountDeletionError::Unavailable));
    assert_eq!(checks.check(&standing, &owner).await, Ok(false));
    assert_eq!(source.point_reads.load(Ordering::SeqCst), 3);
}

#[tokio::test(start_paused = true)]
async fn pending_checks_spend_only_the_original_read_budget() {
    let (source, gate) = fixture(Ok(false), true);
    let standing: Arc<dyn AccountStanding> = gate.clone();
    let checks = ReadChecks::default();
    let owner = SubjectId::new("owner");
    let started = tokio::time::Instant::now();
    let (first, second) = tokio::join!(
        checks.check(&standing, &owner),
        checks.check(&standing, &owner)
    );
    assert_eq!(started.elapsed(), POINT_READ_BUDGET);
    assert_eq!(first, Err(AccountDeletionError::Unavailable));
    assert_eq!(second, Err(AccountDeletionError::Unavailable));
    assert_eq!(source.point_reads.load(Ordering::SeqCst), 1);
    assert_eq!(source.resources.load(Ordering::SeqCst), 0);
    assert_eq!(gate.point_reads.available_permits(), MAX_POINT_READS);
}

#[tokio::test(start_paused = true)]
async fn cancelling_the_last_reader_releases_the_only_database_query() {
    let (source, gate) = fixture(Ok(false), true);
    let standing: Arc<dyn AccountStanding> = gate.clone();
    let checks = ReadChecks::default();
    let owner = SubjectId::new("owner");
    let mut first = Box::pin(checks.check(&standing, &owner));
    let mut second = Box::pin(checks.check(&standing, &owner));
    assert!(futures_util::poll!(&mut first).is_pending());
    assert!(futures_util::poll!(&mut second).is_pending());
    tokio::time::advance(Duration::from_millis(10)).await;
    assert!(futures_util::poll!(&mut first).is_pending());
    drop(first);
    assert!(futures_util::poll!(&mut second).is_pending());
    assert_eq!(source.resources.load(Ordering::SeqCst), 1);
    drop(second);
    assert_eq!(source.resources.load(Ordering::SeqCst), 0);
    assert_eq!(source.point_reads.load(Ordering::SeqCst), 1);
    assert_eq!(gate.point_reads.available_permits(), MAX_POINT_READS);
}

#[tokio::test(start_paused = true)]
async fn cancelled_and_expired_checks_never_dispatch_or_hold_queue_slots() {
    let (source, gate) = fixture(Ok(false), false);
    let standing: Arc<dyn AccountStanding> = gate;
    let checks = ReadChecks::default();
    let owner = SubjectId::new("owner");
    let mut pending = Vec::new();
    for _ in 0..MAX_POINT_READS + MAX_POINT_WAITERS {
        let mut read = Box::pin(checks.check(&standing, &owner));
        assert!(futures_util::poll!(&mut read).is_pending());
        pending.push(read);
    }
    assert_eq!(
        checks.check(&standing, &owner).await,
        Err(AccountDeletionError::Unavailable)
    );
    drop(pending);
    let mut expired = Box::pin(checks.check(&standing, &owner));
    assert!(futures_util::poll!(&mut expired).is_pending());
    tokio::time::advance(POINT_READ_BUDGET).await;
    assert_eq!(expired.await, Err(AccountDeletionError::Unavailable));
    assert_eq!(source.point_reads.load(Ordering::SeqCst), 0);
    assert_eq!(checks.check(&standing, &owner).await, Ok(false));
    assert_eq!(source.point_reads.load(Ordering::SeqCst), 1);
}
