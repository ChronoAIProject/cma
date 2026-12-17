use super::*;

use axum::{body::Body, routing::post, Router};
use cma_am_auth::request_audit::Credential;
use layer2_core::{ActivityId, ActivityQuery, ActivityStore, Page, SubjectId};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Mutex,
};
use tower::ServiceExt;

#[derive(Default)]
pub(crate) struct Store {
    pub(crate) rows: Mutex<Vec<ActivityRecord>>,
    reserve_failure: AtomicBool,
    stalled_reservation: bool,
    partial_batch: bool,
    reservation_batches: AtomicUsize,
    confirmation_batches: AtomicUsize,
    lose_reply: bool,
    lose_binding_reply: bool,
    refuse_binding: bool,
    wrong_record: bool,
    write_delay: Duration,
    read_delay: Duration,
    reads: AtomicUsize,
    finish_failure: AtomicBool,
}

#[async_trait::async_trait]
impl ActivityStore for Store {
    async fn append(&self, row: &ActivityRecord) -> Result<(), StoreError> {
        if self.stalled_reservation {
            tokio::time::sleep(STORAGE_TIMEOUT * 2).await;
        }
        if self.reserve_failure.load(Ordering::SeqCst) {
            return Err(StoreError::Unavailable("fixture".into()));
        }
        self.rows.lock().unwrap().push(row.clone());
        if !self.write_delay.is_zero() {
            tokio::time::sleep(self.write_delay).await;
        }
        if self.lose_reply {
            return Err(StoreError::Unavailable("reply lost".into()));
        }
        Ok(())
    }

    async fn reserve_attempts(&self, rows: &[ActivityRecord]) -> Result<(), StoreError> {
        self.reservation_batches.fetch_add(1, Ordering::Relaxed);
        for (index, row) in rows.iter().enumerate() {
            if self.partial_batch && index % 2 == 1 {
                continue;
            }
            self.append(row).await?;
        }
        if self.partial_batch {
            return Err(StoreError::Unavailable("partial write".into()));
        }
        Ok(())
    }

    async fn attempt(&self, id: &ActivityId) -> Result<Option<ActivityRecord>, StoreError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        if !self.read_delay.is_zero() {
            tokio::time::sleep(self.read_delay).await;
        }
        let mut found = self
            .rows
            .lock()
            .unwrap()
            .iter()
            .find(|row| &row.id == id)
            .cloned();
        if self.wrong_record {
            if let Some(row) = &mut found {
                row.detail.record(DetailKey::RequestMethod, "DELETE");
            }
        }
        Ok(found)
    }

    async fn attempts(&self, ids: &[ActivityId]) -> Result<Vec<ActivityRecord>, StoreError> {
        self.confirmation_batches.fetch_add(1, Ordering::Relaxed);
        Ok(self
            .rows
            .lock()
            .unwrap()
            .iter()
            .filter(|r| ids.contains(&r.id))
            .cloned()
            .collect())
    }

    async fn identify_attempt(&self, row: &ActivityRecord) -> Result<(), StoreError> {
        if self.refuse_binding {
            return Err(StoreError::Unavailable("binding did not commit".into()));
        }
        let mut rows = self.rows.lock().unwrap();
        let pending = rows
            .iter_mut()
            .find(|pending| pending.id == row.id)
            .unwrap();
        assert!(pending.actor.is_none());
        *pending = row.clone();
        if self.lose_binding_reply {
            return Err(StoreError::Unavailable("binding reply lost".into()));
        }
        Ok(())
    }

    async fn finish_attempt(
        &self,
        id: &ActivityId,
        outcome: &ActivityOutcome,
        status: u16,
    ) -> Result<(), StoreError> {
        if self.finish_failure.load(Ordering::SeqCst) {
            return Err(StoreError::Unavailable("fixture".into()));
        }
        let mut rows = self.rows.lock().unwrap();
        let row = rows.iter_mut().find(|row| &row.id == id).unwrap();
        assert_eq!(
            row.outcome,
            ActivityOutcome::Failed(ACTIVITY_OUTCOME_UNCONFIRMED.into())
        );
        row.outcome = outcome.clone();
        row.detail.record(DetailKey::HttpStatus, status.to_string());
        Ok(())
    }

    async fn finish_timed_attempt(
        &self,
        id: &ActivityId,
        outcome: &ActivityOutcome,
        status: u16,
        duration: Duration,
    ) -> Result<(), StoreError> {
        self.finish_attempt(id, outcome, status).await?;
        let mut rows = self.rows.lock().unwrap();
        let row = rows.iter_mut().find(|row| &row.id == id).unwrap();
        row.detail
            .record(DetailKey::DurationMs, duration.as_millis().to_string());
        Ok(())
    }

    async fn list(&self, _: &ActivityQuery) -> Result<Page<ActivityRecord>, StoreError> {
        Ok(Page::new(self.rows.lock().unwrap().clone(), None))
    }
}

#[tokio::test(start_paused = true)]
async fn concurrent_audit_reservations_dispatch_only_confirmed_requests_within_two_seconds() {
    for (stalled_reservation, partial_batch) in [(false, false), (false, true), (true, false)] {
        let store = Arc::new(Store {
            stalled_reservation,
            partial_batch,
            ..Store::default()
        });
        let admission = Admission::new(
            &ActivityRecorder::new(ActivityService::new(store.clone())),
            None,
        );
        let calls = Arc::new(AtomicUsize::new(0));
        let handler_calls = calls.clone();
        let app = Router::new()
            .route(
                "/fixture",
                axum::routing::get(move || {
                    let calls = handler_calls.clone();
                    async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        StatusCode::OK
                    }
                }),
            )
            .layer(axum::middleware::from_fn_with_state(
                admission.clone(),
                audit,
            ));
        let pressure = admission.slots.try_acquire().unwrap();
        let started = tokio::time::Instant::now();
        let results = futures_util::future::join_all((0..9).map(|_| {
            app.clone()
                .oneshot(Request::get("/fixture").body(Body::empty()).unwrap())
        }))
        .await;
        assert!(store.reservation_batches.load(Ordering::Relaxed) > 0);
        for response in results {
            let response = response.unwrap();
            let id = response
                .headers()
                .get(crate::X_REQUEST_ID)
                .unwrap()
                .to_str()
                .unwrap();
            let retained = store.rows.lock().unwrap().iter().any(|row| {
                row.detail
                    .get(DetailKey::RequestId)
                    .is_some_and(|v| v == id)
            });
            assert_eq!(
                response.status(),
                if retained {
                    StatusCode::OK
                } else {
                    StatusCode::SERVICE_UNAVAILABLE
                }
            );
        }
        let count = calls.load(Ordering::SeqCst);
        assert_eq!(count, store.rows.lock().unwrap().len());
        assert_eq!(
            store.confirmation_batches.load(Ordering::Relaxed),
            usize::from(stalled_reservation || partial_batch)
        );
        assert_eq!(store.reads.load(Ordering::Relaxed), 0);
        if stalled_reservation {
            assert_eq!(count, 0);
            assert_eq!(started.elapsed(), STORAGE_TIMEOUT);
        } else if partial_batch {
            assert!((1..9).contains(&count));
        } else {
            assert_eq!(count, 9);
        }
        drop(pressure);
        assert_eq!(admission.slots.available_permits(), IN_FLIGHT);
    }
}

#[tokio::test(start_paused = true)]
async fn lost_binding_reply_requires_the_exact_identified_record_under_the_same_budget() {
    for (lost, wrong, refused, delay, expected) in [
        (false, false, false, Duration::ZERO, StatusCode::ACCEPTED),
        (true, false, false, Duration::ZERO, StatusCode::ACCEPTED),
        (
            true,
            true,
            false,
            Duration::ZERO,
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        (
            false,
            false,
            true,
            Duration::ZERO,
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        (
            true,
            false,
            false,
            STORAGE_TIMEOUT * 2,
            StatusCode::SERVICE_UNAVAILABLE,
        ),
    ] {
        let store = Arc::new(Store {
            lose_binding_reply: lost,
            refuse_binding: refused,
            wrong_record: wrong,
            read_delay: delay,
            ..Store::default()
        });
        let admission = Admission::new(
            &ActivityRecorder::new(ActivityService::new(store.clone())),
            None,
        );
        let app = Router::new()
            .route(
                "/fixture",
                post(|| async {
                    match request_audit::bind(VerifiedActor {
                        subject: SubjectId::new("verified"),
                        channel: ActivityChannel::Api,
                        credential: Credential::AgentKey,
                        scope: "personal",
                    })
                    .await
                    {
                        Ok(()) => StatusCode::ACCEPTED,
                        Err(_) => StatusCode::SERVICE_UNAVAILABLE,
                    }
                }),
            )
            .layer(axum::middleware::from_fn_with_state(
                admission.clone(),
                audit,
            ));
        let started = tokio::time::Instant::now();
        let response = app
            .oneshot(Request::post("/fixture").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), expected);
        assert!(started.elapsed() <= STORAGE_TIMEOUT);
        assert_eq!(
            store.reads.load(Ordering::SeqCst),
            usize::from(lost || refused)
        );
        assert_eq!(admission.slots.available_permits(), IN_FLIGHT);
        let rows = store.rows.lock().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].actor,
            (!refused).then(|| SubjectId::new("verified"))
        );
    }
}

#[tokio::test(start_paused = true)]
async fn slow_reservation_confirms_once_without_shortening_the_original_write() {
    for (write_ms, read_ms, lost, wrong, expected_ms, expected) in [
        (2_500, 50, false, false, 1_550, StatusCode::ACCEPTED),
        (1_900, 50, false, true, 1_900, StatusCode::ACCEPTED),
        (1_900, 800, false, false, 1_900, StatusCode::ACCEPTED),
        (1_600, 200, true, false, 1_700, StatusCode::ACCEPTED),
        (
            2_000,
            800,
            false,
            false,
            2_000,
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        (
            2_500,
            500,
            false,
            false,
            2_000,
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        (
            2_500,
            50,
            false,
            true,
            2_000,
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        (
            2_500,
            800,
            false,
            false,
            2_000,
            StatusCode::SERVICE_UNAVAILABLE,
        ),
    ] {
        let store = Arc::new(Store {
            lose_reply: lost,
            wrong_record: wrong,
            write_delay: Duration::from_millis(write_ms),
            read_delay: Duration::from_millis(read_ms),
            ..Store::default()
        });
        let admission = Admission::new(
            &ActivityRecorder::new(ActivityService::new(store.clone())),
            None,
        );
        let app = Router::new()
            .route("/fixture", post(|| async { StatusCode::ACCEPTED }))
            .layer(axum::middleware::from_fn_with_state(
                admission.clone(),
                audit,
            ));
        let started = tokio::time::Instant::now();
        let mut response =
            Box::pin(app.oneshot(Request::post("/fixture").body(Body::empty()).unwrap()));
        assert!(futures_util::poll!(&mut response).is_pending());
        tokio::time::advance(Duration::from_millis(1_499)).await;
        assert!(futures_util::poll!(&mut response).is_pending());
        assert_eq!(store.reads.load(Ordering::SeqCst), 0);
        tokio::time::advance(Duration::from_millis(1)).await;
        assert!(futures_util::poll!(&mut response).is_pending());
        assert_eq!(store.reads.load(Ordering::SeqCst), 1);
        assert_eq!(admission.slots.available_permits(), IN_FLIGHT - 1);
        assert_eq!(response.await.unwrap().status(), expected);
        assert_eq!(started.elapsed(), Duration::from_millis(expected_ms));
        assert_eq!(admission.slots.available_permits(), IN_FLIGHT);
        assert_eq!(store.reads.load(Ordering::SeqCst), 1);
        let rows = store.rows.lock().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].detail.get(DetailKey::HttpStatus).is_some(),
            expected.is_success()
        );
    }
}

#[tokio::test(start_paused = true)]
async fn only_an_exact_reservation_can_confirm_a_lost_reply_within_the_write_budget() {
    for (lost, wrong, delay, expected) in [
        (false, false, Duration::ZERO, StatusCode::ACCEPTED),
        (true, false, Duration::ZERO, StatusCode::ACCEPTED),
        (true, true, Duration::ZERO, StatusCode::SERVICE_UNAVAILABLE),
        (
            true,
            false,
            STORAGE_TIMEOUT,
            StatusCode::SERVICE_UNAVAILABLE,
        ),
    ] {
        let store = Arc::new(Store {
            lose_reply: lost,
            wrong_record: wrong,
            read_delay: delay,
            ..Store::default()
        });
        let admission = Admission::new(
            &ActivityRecorder::new(ActivityService::new(store.clone())),
            None,
        );
        let held = admission.slots.try_acquire_many(IN_FLIGHT as u32).unwrap();
        let app = Router::new()
            .route("/fixture", post(|| async { StatusCode::ACCEPTED }))
            .layer(axum::middleware::from_fn_with_state(
                admission.clone(),
                audit,
            ));
        let mut response =
            Box::pin(app.oneshot(Request::post("/fixture").body(Body::empty()).unwrap()));
        assert!(futures_util::poll!(&mut response).is_pending());
        tokio::time::advance(STORAGE_TIMEOUT / 2).await;
        drop(held);
        if !delay.is_zero() {
            assert!(futures_util::poll!(&mut response).is_pending());
            assert_eq!(admission.slots.available_permits(), IN_FLIGHT - 1);
            tokio::time::advance(STORAGE_TIMEOUT / 2 + Duration::from_millis(1)).await;
        }
        assert_eq!(response.await.unwrap().status(), expected);
        assert_eq!(store.reads.load(Ordering::SeqCst), usize::from(lost));
        assert_eq!(admission.slots.available_permits(), IN_FLIGHT);
        let rows = store.rows.lock().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].detail.get(DetailKey::HttpStatus).is_some(),
            expected.is_success()
        );
    }
}

#[tokio::test]
async fn stalled_handlers_do_not_spend_audit_storage_capacity() {
    let store = Arc::new(Store::default());
    let admission = Admission::new(
        &ActivityRecorder::new(ActivityService::new(store.clone())),
        None,
    );
    let release = Arc::new(Semaphore::new(0));
    let app = Router::new()
        .route(
            "/fixture",
            post({
                let release = release.clone();
                move || {
                    let release = release.clone();
                    async move {
                        request_audit::bind(VerifiedActor {
                            subject: SubjectId::new("verified"),
                            channel: ActivityChannel::Api,
                            credential: Credential::AgentKey,
                            scope: "personal",
                        })
                        .await
                        .unwrap();
                        release.acquire().await.unwrap().forget();
                        StatusCode::ACCEPTED
                    }
                }
            }),
        )
        .layer(axum::middleware::from_fn_with_state(
            admission.clone(),
            audit,
        ));
    let mut pending = Vec::new();
    for _ in 0..100 {
        // Give each arrival its own cooperative scheduling budget.
        tokio::task::yield_now().await;
        let request = Request::post("/fixture").body(Body::empty()).unwrap();
        let mut response = Box::pin(app.clone().oneshot(request));
        if let std::task::Poll::Ready(result) = futures_util::poll!(response.as_mut()) {
            panic!(
                "request {} returned {} before release",
                pending.len() + 1,
                result.unwrap().status()
            );
        }
        pending.push(response);
    }
    assert_eq!(admission.slots.available_permits(), IN_FLIGHT);
    assert_eq!(store.rows.lock().unwrap().len(), 100);
    drop(pending.pop());
    release.add_permits(pending.len());
    for request in pending {
        assert_eq!(request.await.unwrap().status(), StatusCode::ACCEPTED);
    }
    let rows = store.rows.lock().unwrap();
    assert_eq!(rows.len(), 100);
    assert!(rows.iter().all(|row| row.actor.is_some()));
    assert!(rows[..99]
        .iter()
        .all(|row| row.outcome == ActivityOutcome::Succeeded
            && row.detail.get(DetailKey::HttpStatus) == Some("202")));
    assert_eq!(
        rows[99].outcome,
        ActivityOutcome::Failed(ACTIVITY_OUTCOME_UNCONFIRMED.into())
    );
    assert_eq!(admission.slots.available_permits(), IN_FLIGHT);
}

#[tokio::test]
async fn storage_backpressure_releases_waiters_and_cancelled_writes() {
    let admission = Admission::new(
        &ActivityRecorder::new(ActivityService::new(Arc::new(Store::default()))),
        None,
    );
    let mut writes = Vec::new();
    for _ in 0..IN_FLIGHT {
        let mut write = Box::pin(admission.write(std::future::pending()));
        assert!(futures_util::poll!(write.as_mut()).is_pending());
        writes.push(write);
    }
    assert_eq!(admission.slots.available_permits(), 0);
    let mut waiting = Box::pin(admission.write(async { Ok(()) }));
    assert!(futures_util::poll!(waiting.as_mut()).is_pending());
    let mut next = Box::pin(admission.write(async { Ok(()) }));
    assert!(futures_util::poll!(next.as_mut()).is_pending());
    drop(waiting);
    drop(writes.pop());
    next.await.unwrap();
    drop(writes);
    assert_eq!(admission.slots.available_permits(), IN_FLIGHT);
}

#[tokio::test(start_paused = true)]
async fn waiting_and_writing_share_one_deadline() {
    let admission = Admission::new(
        &ActivityRecorder::new(ActivityService::new(Arc::new(Store::default()))),
        None,
    );
    let pressure = admission.slots.try_acquire_many(IN_FLIGHT as u32).unwrap();
    let mut write = Box::pin(admission.write(std::future::pending()));
    assert!(futures_util::poll!(write.as_mut()).is_pending());
    tokio::time::advance(STORAGE_TIMEOUT / 2).await;
    drop(pressure);
    assert!(futures_util::poll!(write.as_mut()).is_pending());
    assert_eq!(admission.slots.available_permits(), IN_FLIGHT - 1);
    tokio::time::advance(STORAGE_TIMEOUT / 2 + Duration::from_millis(1)).await;
    assert!(matches!(
        futures_util::poll!(write.as_mut()),
        std::task::Poll::Ready(Err(StoreError::Unavailable(_)))
    ));
    assert_eq!(admission.slots.available_permits(), IN_FLIGHT);
}

#[tokio::test(start_paused = true)]
async fn an_expired_reservation_leaves_storage_and_dispatch_to_the_next_request() {
    let store = Arc::new(Store::default());
    let admission = Admission::new(
        &ActivityRecorder::new(ActivityService::new(store.clone())),
        None,
    );
    let held = admission.slots.try_acquire_many(IN_FLIGHT as u32).unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let app = Router::new()
        .route(
            "/fixture",
            post({
                let calls = calls.clone();
                move || async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    StatusCode::ACCEPTED
                }
            }),
        )
        .layer(axum::middleware::from_fn_with_state(
            admission.clone(),
            audit,
        ));
    let request = || Request::post("/fixture").body(Body::empty()).unwrap();
    let mut expired = Box::pin(app.clone().oneshot(request()));
    assert!(futures_util::poll!(&mut expired).is_pending());
    tokio::time::advance(STORAGE_TIMEOUT + Duration::from_millis(1)).await;
    drop(held);
    assert_eq!(
        expired.await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert!(store.rows.lock().unwrap().is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        app.oneshot(request()).await.unwrap().status(),
        StatusCode::ACCEPTED
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(store.rows.lock().unwrap().len(), 1);
    assert_eq!(admission.slots.available_permits(), IN_FLIGHT);
}

#[tokio::test(start_paused = true)]
async fn a_reservation_outliving_the_read_budget_never_starts_authentication() {
    let store = Arc::new(Store::default());
    let admission = Admission::new(
        &ActivityRecorder::new(ActivityService::new(store.clone())),
        None,
    );
    let held = admission.slots.try_acquire_many(IN_FLIGHT as u32).unwrap();
    let app = Router::new()
        .route("/fixture", axum::routing::get(|| async { StatusCode::OK }))
        .layer(axum::middleware::from_fn_with_state(
            admission.clone(),
            audit,
        ));
    let mut request = Request::get("/fixture").body(Body::empty()).unwrap();
    request
        .extensions_mut()
        .insert(crate::activity::ReadDeadline(
            tokio::time::Instant::now() + Duration::from_millis(1500),
        ));
    let mut response = Box::pin(app.oneshot(request));
    assert!(futures_util::poll!(&mut response).is_pending());
    tokio::time::advance(Duration::from_millis(1501)).await;
    drop(held);
    let response = response.await.unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let rows = store.rows.lock().unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].actor.is_none());
    assert_eq!(rows[0].outcome, ActivityOutcome::Failed("503".into()));
}

#[tokio::test(start_paused = true)]
async fn storage_timeout_blocks_dispatch_but_never_replaces_a_completed_response() {
    let store = Arc::new(Store::default());
    let admission = Admission::new(
        &ActivityRecorder::new(ActivityService::new(store.clone())),
        None,
    );
    let app = Router::new()
        .route(
            "/fixture",
            post({
                let admission = admission.clone();
                move || {
                    let admission = admission.clone();
                    async move {
                        // Saturate writes only after the reservation has committed.
                        admission
                            .slots
                            .try_acquire_many(IN_FLIGHT as u32)
                            .unwrap()
                            .forget();
                        StatusCode::ACCEPTED
                    }
                }
            }),
        )
        .layer(axum::middleware::from_fn_with_state(
            admission.clone(),
            audit,
        ));
    let send = || {
        app.clone()
            .oneshot(Request::post("/fixture").body(Body::empty()).unwrap())
    };
    let pressure = admission.slots.try_acquire_many(IN_FLIGHT as u32).unwrap();
    let denied = send().await.unwrap();
    assert_eq!(denied.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(denied.headers().contains_key("x-request-id"));
    assert!(store.rows.lock().unwrap().is_empty());
    drop(pressure);
    let accepted = send().await.unwrap();
    assert_eq!(accepted.status(), StatusCode::ACCEPTED);
    let rows = store.rows.lock().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].outcome,
        ActivityOutcome::Failed(ACTIVITY_OUTCOME_UNCONFIRMED.into())
    );
}

#[tokio::test(start_paused = true)]
async fn audit_binds_verified_identity_and_final_result_to_one_attempt() {
    let store = Arc::new(Store::default());
    let calls = Arc::new(AtomicUsize::new(0));
    let app = Router::new()
        .route(
            "/api/v1/agents/{id}/input",
            post({
                let calls = calls.clone();
                let store = store.clone();
                move |headers: axum::http::HeaderMap| {
                    let calls = calls.clone();
                    let store = store.clone();
                    async move {
                        let (channel, credential) = if headers.contains_key("fixture-session") {
                            (ActivityChannel::Web, Credential::WebSession)
                        } else {
                            (ActivityChannel::Api, Credential::AgentKey)
                        };
                        request_audit::bind(VerifiedActor {
                            subject: SubjectId::new("verified"),
                            channel,
                            credential,
                            scope: "personal",
                        })
                        .await
                        .unwrap();
                        assert!(store.rows.lock().unwrap().iter().any(|row| {
                            row.actor.as_ref() == Some(&SubjectId::new("verified"))
                                && row.outcome
                                    == ActivityOutcome::Failed(ACTIVITY_OUTCOME_UNCONFIRMED.into())
                        }));
                        tokio::time::sleep(Duration::from_millis(37)).await;
                        calls.fetch_add(1, Ordering::SeqCst);
                        StatusCode::ACCEPTED
                    }
                }
            }),
        )
        .layer(axum::middleware::from_fn_with_state(
            Admission::new(
                &ActivityRecorder::new(ActivityService::new(store.clone())),
                None,
            ),
            audit,
        ));
    let submitted_id = "00000000-0000-0000-0000-000000000001";
    let target = "agt_0123456789abcdef0123456789abcdef";
    let send = |session: bool| {
        let mut request =
            Request::post(format!("/api/v1/agents/{target}/input?credential=discard"))
                .header("x-request-id", submitted_id)
                .header("x-cma-client", "sdk")
                .header("x-cma-actor", "forged")
                .body(Body::from("prompt-secret"))
                .unwrap();
        if session {
            request
                .headers_mut()
                .insert("fixture-session", HeaderValue::from_static("true"));
        }
        request
    };
    for (index, channel) in ["web", "sdk"].into_iter().enumerate() {
        let response = app.clone().oneshot(send(index == 0)).await.unwrap();
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        let returned = response.headers()["x-request-id"].to_str().unwrap();
        assert_ne!(returned, submitted_id);
        let rows = store.rows.lock().unwrap();
        let row = &rows[index];
        assert_eq!(row.detail.get(DetailKey::RequestId), Some(returned));
        assert_eq!(row.detail.get(DetailKey::ActivityChannel), Some(channel));
        assert_eq!(
            row.detail.get(DetailKey::RequestRoute),
            Some("/api/v1/agents/{id}/input")
        );
        assert_eq!(row.detail.get(DetailKey::HttpStatus), Some("202"));
        assert_eq!(row.detail.get(DetailKey::DurationMs), Some("37"));
        assert_eq!(row.target, Some(ActivityTarget::Resource(target.into())));
        let serialized = serde_json::to_string(row).unwrap();
        for forbidden in [
            "prompt-secret",
            "credential=discard",
            "forged",
            submitted_id,
        ] {
            assert!(!serialized.contains(forbidden));
        }
    }
    store.reserve_failure.store(true, Ordering::SeqCst);
    assert_eq!(
        app.clone().oneshot(send(false)).await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    store.reserve_failure.store(false, Ordering::SeqCst);
    store.finish_failure.store(true, Ordering::SeqCst);
    assert_eq!(
        app.oneshot(send(false)).await.unwrap().status(),
        StatusCode::ACCEPTED
    );
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    let rows = store.rows.lock().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[2].detail.get(DetailKey::DurationMs), None);
    assert_eq!(
        rows[2].outcome,
        ActivityOutcome::Failed(ACTIVITY_OUTCOME_UNCONFIRMED.into())
    );
    assert_ne!(
        rows[0].detail.get(DetailKey::RequestId),
        rows[1].detail.get(DetailKey::RequestId)
    );
}
