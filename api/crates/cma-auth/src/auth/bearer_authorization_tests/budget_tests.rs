use super::*;

#[tokio::test]
async fn cold_discovery_is_shared_across_one_hundred_independently_verified_subjects() {
    let f = Fixture::new().await;
    *f.auth.metadata.write().await = None;
    f.control.token_subjects.store(true, Ordering::SeqCst);
    let requests = (0..100).map(|i| {
        let auth = &f.auth;
        async move {
            let mut headers = HeaderMap::new();
            headers.insert(
                "authorization",
                format!("Bearer fixture-{i}").parse().unwrap(),
            );
            let request = auth
                .resolve_request_with_proxy_inventory(
                    &headers,
                    false,
                    None,
                    None,
                    false,
                    false,
                    if i % 2 == 0 {
                        BearerUse::Profile
                    } else {
                        BearerUse::Read
                    },
                    None,
                )
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                request.subject.as_str(),
                format!("fixture-subject-fixture-{i}")
            );
            assert!(request
                .authorization
                .allows(layer2_core::Capability::UseOwnSandboxes));
        }
    });
    // Poll every caller before the loopback server can complete the first discovery.
    let mut wave = Box::pin(futures_util::future::join_all(requests));
    assert!(futures_util::poll!(&mut wave).is_pending());
    wave.await;
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 100);
    assert_eq!(f.control.userinfo_calls.load(Ordering::SeqCst), 50);
    assert_eq!(f.control.discovery_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn waiting_for_cold_discovery_obeys_the_callers_own_deadline() {
    let f = Fixture::new().await;
    let mut initializing = f.auth.metadata.write().await;
    *initializing = None;
    tokio::time::pause();
    let budget = Duration::from_millis(25);
    let deadline = tokio::time::Instant::now() + budget;
    let mut waiting = Box::pin(f.auth.verification_metadata_until(deadline));
    assert!(futures_util::poll!(&mut waiting).is_pending());
    let result = tokio::time::timeout(budget * 2, waiting)
        .await
        .expect("waiting for a different caller must observe the discovery deadline");
    assert!(matches!(
        result,
        Err(ProviderVerificationError::Transient("timeout"))
    ));
    assert_eq!(f.control.discovery_calls.load(Ordering::SeqCst), 0);
    drop(initializing);
    tokio::time::resume();
    assert_eq!(
        f.auth.metadata().await.unwrap().token_endpoint,
        f.metadata.token_endpoint
    );
    assert_eq!(f.control.discovery_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn login_callback_waits_for_verification_capacity_before_contacting_the_provider() {
    let f = Fixture::new().await;
    let held = f.auth.verification_slots.acquire_many(64).await.unwrap();
    let mut login = Box::pin(identity::resolve_subject(
        &f.auth,
        &f.metadata,
        "fixture-login",
    ));
    assert!(futures_util::poll!(&mut login).is_pending());
    assert_eq!(f.auth.verification_waiters.available_permits(), 63);
    assert_eq!(f.control.userinfo_calls.load(Ordering::SeqCst), 0);
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 0);
    drop(held);
    let (owner, permissions, _) = login.await.unwrap();
    assert_eq!(owner.as_str(), "fixture-owner");
    assert_eq!(permissions, ["cma:sandbox:use"]);
    assert_eq!(f.control.userinfo_calls.load(Ordering::SeqCst), 1);
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 1);
    assert_eq!(f.auth.verification_waiters.available_permits(), 64);
}

#[tokio::test]
async fn brief_burst_of_distinct_subjects_shares_the_live_verification_limit() {
    for millis in [100, 300, 500, 900] {
        verify_burst(Duration::from_millis(millis)).await;
    }
}

async fn verify_burst(latency: Duration) {
    let f = Fixture::new().await;
    f.control.token_subjects.store(true, Ordering::SeqCst);
    let gate = f.block().await;
    let mut requests = tokio::task::JoinSet::new();
    for n in 0..100 {
        let auth = f.auth.clone();
        requests.spawn(async move {
            let token = format!("fixture-burst-{n}");
            let result = identity::request_for_bearer(&auth, token.clone()).await;
            (token, result)
        });
    }
    f.arrived(64).await;
    assert_eq!(f.auth.verification_slots.available_permits(), 0);
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 64);
    // Both batches see the same provider latency under one total budget.
    tokio::time::sleep(latency).await;
    gate.release.add_permits(64);
    f.arrived(36).await;
    tokio::time::sleep(latency).await;
    gate.release.add_permits(36);
    let mut verified = 0;
    while let Some(result) = requests.join_next().await {
        let (token, request) = result.unwrap();
        if let Ok(Some(request)) = request {
            assert_eq!(request.subject.as_str(), format!("fixture-subject-{token}"));
            verified += 1;
        }
    }
    assert_eq!(verified, 100);
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 100);
    assert_eq!(f.control.userinfo_calls.load(Ordering::SeqCst), 0);
    assert_eq!(f.auth.verification_slots.available_permits(), 64);
    assert_eq!(f.auth.verification_waiters.available_permits(), 64);
    assert!(f.auth.bearer_verifications.entries.lock().await.is_empty());
}

#[tokio::test]
async fn admission_and_provider_share_the_original_deadline() {
    let f = Fixture::new().await;
    let gate = f.block().await;
    let held = f.auth.verification_slots.acquire_many(64).await.unwrap();
    tokio::time::pause();
    let budget = Duration::from_millis(1200);
    let deadline = tokio::time::Instant::now() + budget;
    let pending = crate::auth::identity_retry::verify_detailed_with_profile(
        &f.auth,
        Some(&f.metadata),
        "fixture-queued",
        None,
        None,
        VerificationWindow {
            start: tokio::time::Instant::now(),
            budget,
        },
        false,
    );
    tokio::pin!(pending);
    assert!(futures_util::poll!(&mut pending).is_pending());
    assert_eq!(f.auth.verification_waiters.available_permits(), 63);
    tokio::time::advance(Duration::from_millis(900)).await;
    drop(held);
    tokio::time::resume();
    tokio::select! {
        _ = &mut pending => panic!("provider is still blocked"),
        _ = f.arrived(1) => {}
    }
    tokio::time::pause();
    let remaining = deadline - tokio::time::Instant::now();
    tokio::time::advance(remaining - Duration::from_millis(1)).await;
    assert!(futures_util::poll!(&mut pending).is_pending());
    tokio::time::advance(Duration::from_millis(1)).await;
    assert!(matches!(
        pending.await,
        Err(VerificationFailure {
            cause: VerificationCause::VerificationDeadline,
            ..
        })
    ));
    crate::dependency_test_support::assert_deadline(deadline);
    gate.release.add_permits(1);
    tokio::time::advance(Duration::from_secs(60)).await;
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 1);
    assert_eq!(f.control.userinfo_calls.load(Ordering::SeqCst), 0);
    assert_eq!(f.auth.verification_slots.available_permits(), 64);
    assert_eq!(f.auth.verification_waiters.available_permits(), 64);
}

#[tokio::test]
async fn cancelled_or_expired_waiters_leave_no_provider_work() {
    let f = Fixture::new().await;
    let held = f.auth.verification_slots.acquire_many(64).await.unwrap();
    let pending = f.verify("fixture-cancel-before-admission");
    f.callers("fixture-cancel-before-admission", 1).await;
    assert_eq!(f.auth.verification_waiters.available_permits(), 63);
    pending.abort();
    assert!(matches!(pending.await, Err(error) if error.is_cancelled()));
    assert_eq!(f.auth.verification_waiters.available_permits(), 64);
    let result = verify_with_timeout(
        &f.auth,
        &f.metadata,
        "fixture-expire-before-admission",
        Duration::from_millis(20),
    )
    .await;
    assert!(matches!(
        result,
        Err(ProviderVerificationError::Unavailable(_))
    ));
    assert_eq!(f.auth.verification_waiters.available_permits(), 64);
    drop(held);
    f.verify("fixture-fresh").await.unwrap().unwrap();
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn thousand_distinct_invalid_bearers_cannot_overflow_the_bounded_queue() {
    let f = Fixture::new().await;
    f.control.active.store(false, Ordering::SeqCst);
    let gate = f.block().await;
    let mut admitted = Vec::new();
    for n in 0..64 {
        let auth = f.auth.clone();
        admitted.push(tokio::spawn(async move {
            identity::request_for_bearer(&auth, format!("invalid-admitted-{n}")).await
        }));
    }
    f.arrived(64).await;
    assert_eq!(f.auth.verification_slots.available_permits(), 0);
    let mut waiting = tokio::task::JoinSet::new();
    for n in 0..64 {
        let auth = f.auth.clone();
        waiting.spawn(async move {
            identity::request_for_bearer(&auth, format!("invalid-waiting-{n}")).await
        });
    }
    tokio::time::timeout(Duration::from_millis(500), async {
        while f.auth.verification_waiters.available_permits() != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let mut burst = tokio::task::JoinSet::new();
    for n in 0..1000 {
        let auth = f.auth.clone();
        burst.spawn(async move {
            identity::request_for_bearer(&auth, format!("invalid-burst-{n}")).await
        });
    }
    // Even a stalled provider cannot hold an unbounded backlog of callers.
    tokio::time::timeout(Duration::from_millis(500), async {
        while let Some(result) = burst.join_next().await {
            assert!(result.unwrap().is_err());
        }
    })
    .await
    .expect("overload must be refused before provider work");
    assert_eq!(f.auth.verification_waiters.available_permits(), 0);
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 64);
    assert_eq!(f.auth.verification_slots.available_permits(), 0);
    gate.release.add_permits(128);
    for request in admitted {
        assert!(request.await.unwrap().unwrap().is_none());
    }
    while let Some(result) = waiting.join_next().await {
        assert!(result.unwrap().unwrap().is_none());
    }
    assert_eq!(f.control.userinfo_calls.load(Ordering::SeqCst), 0);
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 128);
    assert_eq!(f.auth.verification_waiters.available_permits(), 64);
    assert_eq!(f.auth.verification_slots.available_permits(), 64);
    assert!(f.auth.bearer_verifications.entries.lock().await.is_empty());
    *f.control.gate.write().await = None;
    f.control.active.store(true, Ordering::SeqCst);
    let valid = identity::request_for_bearer(&f.auth, "valid-after-burst".into())
        .await
        .unwrap()
        .unwrap();
    assert!(valid
        .authorization
        .allows(layer2_core::Capability::UseOwnSandboxes));
    assert_eq!(f.auth.verification_slots.available_permits(), 64);
}

#[tokio::test]
async fn cancellation_and_deadline_restore_verification_capacity() {
    let f = Fixture::new().await;
    let gate = f.block().await;
    let pending = f.verify("cancelled-verification");
    f.arrived(1).await;
    assert_eq!(f.auth.verification_slots.available_permits(), 63);
    pending.abort();
    assert!(matches!(pending.await, Err(error) if error.is_cancelled()));
    assert_eq!(f.auth.verification_slots.available_permits(), 64);
    let result = verify_with_timeout(
        &f.auth,
        &f.metadata,
        "timed-out-verification",
        Duration::from_millis(20),
    )
    .await;
    assert!(matches!(
        result,
        Err(ProviderVerificationError::Unavailable(_))
    ));
    assert_eq!(f.auth.verification_slots.available_permits(), 64);
    *f.control.gate.write().await = None;
    gate.release.add_permits(2);
    assert!(
        identity::request_for_bearer(&f.auth, "valid-after-cancellation".into())
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(f.auth.verification_slots.available_permits(), 64);
}

#[tokio::test]
async fn delayed_flight_leader_keeps_the_original_provider_deadline() {
    let mut f = Fixture::new().await;
    Arc::get_mut(&mut f.auth).unwrap().agent_key_service_id = Some("fixture-service".into());
    let gate = f.block().await;
    let token = "nyx_fixture";
    let usage = BearerUse::Request;
    let flight = f.auth.bearer_verifications.acquire(&usage.key(token)).await;
    // A cancelled initializer leaves the next caller to start verification.
    let mut first = Box::pin(flight.result.get_or_init(std::future::pending));
    assert!(futures_util::poll!(&mut first).is_pending());

    tokio::time::pause();
    let deadline = tokio::time::Instant::now() + PROVIDER_VERIFICATION_TIMEOUT;
    let mut pending = Box::pin(verify_subject_detailed(&f.auth, &f.metadata, token));
    assert!(futures_util::poll!(&mut pending).is_pending());
    tokio::time::advance(Duration::from_millis(50)).await;
    drop(first);
    tokio::time::resume();
    tokio::select! {
        _ = &mut pending => panic!("provider is still blocked"),
        _ = f.arrived(1) => {}
    }
    tokio::time::pause();
    let remaining = deadline - tokio::time::Instant::now();
    tokio::time::advance(remaining - Duration::from_millis(1)).await;
    assert!(futures_util::poll!(&mut pending).is_pending());
    let failure = pending.await.err().expect("provider did not send headers");
    crate::dependency_test_support::assert_deadline(deadline);
    assert_eq!(failure.cause, VerificationCause::Provider);
    assert_eq!(
        failure.error,
        ProviderVerificationError::Transient("timeout")
    );
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 1);
    gate.release.add_permits(1);
}

#[tokio::test]
async fn short_leader_timeout_leaves_the_longer_waiter_free_to_verify() {
    let f = Fixture::new().await;
    let gate = f.block().await;
    let token = "fixture-delayed-start";
    let usage = BearerUse::Request;
    let flight = f.auth.bearer_verifications.acquire(&usage.key(token)).await;
    let mut first = Box::pin(flight.result.get_or_init(std::future::pending));
    assert!(futures_util::poll!(&mut first).is_pending());

    tokio::time::pause();
    let budget = Duration::from_millis(1200);
    let deadline = Instant::now() + budget;
    let mut short = Box::pin(verify_optional_metadata(
        &f.auth,
        Some(&f.metadata),
        token,
        budget,
        usage,
    ));
    assert!(futures_util::poll!(&mut short).is_pending());
    let mut long = Box::pin(verify_subject_detailed(&f.auth, &f.metadata, token));
    assert!(futures_util::poll!(&mut long).is_pending());
    tokio::time::advance(Duration::from_millis(50)).await;
    drop(first);
    tokio::time::resume();
    tokio::select! {
        _ = &mut short => panic!("provider is still blocked"),
        _ = f.arrived(1) => {}
    }
    tokio::time::pause();
    // Loopback I/O left a fractional tick. Advance from the original deadline
    // so automatic whole-millisecond jumps cannot carry that offset past it.
    let remaining = deadline - Instant::now();
    tokio::time::advance(remaining - Duration::from_millis(1)).await;
    assert!(futures_util::poll!(&mut short).is_pending());
    tokio::time::advance(Duration::from_millis(1)).await;
    let failure = short.await.err().expect("short caller must time out");
    crate::dependency_test_support::assert_deadline(deadline);
    assert_eq!(failure.cause, VerificationCause::CallerDeadline);
    assert!(!flight.result.initialized());
    tokio::time::resume();
    *f.control.gate.write().await = None;
    gate.release.add_permits(1);
    long.await.unwrap();
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 2);
}
