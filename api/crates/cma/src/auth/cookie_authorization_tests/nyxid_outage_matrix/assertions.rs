use super::*;

pub(super) fn category(entry: Entry, fault: Fault, kind: Kind) -> usize {
    if entry == Entry::ReadProof && kind != Kind::Read {
        2
    } else if entry == Entry::ProxyNoOwner || fault == Fault::Delayed {
        3
    } else if entry == Entry::ReadProof {
        1
    } else {
        0
    }
}
pub(super) async fn run(entry: Entry, fault: Fault, kind: Kind, evidence: bool) {
    if entry.retains_cooldown() && fault == Fault::RateLimited {
        // A longer floor cannot fit a fresh request, even after the provider recovers.
        run_case(entry, Fault::LongBackoff, kind, evidence).await;
    }
    run_case(entry, fault, kind, evidence).await;
}

async fn run_case(entry: Entry, fault: Fault, kind: Kind, evidence: bool) {
    let fixture = fixtures::Fixture::new(entry, evidence).await;
    *fixture.provider.reply.write().await = Some(fault);
    let before = fixture.provider.calls.load(Ordering::SeqCst);
    let keys_before = fixture.provider.jwks_calls.load(Ordering::SeqCst);
    let (response, elapsed) = bounded_request(&fixture, kind).await;
    let category = category(entry, fault, kind);
    check(&fixture, entry, fault, kind, evidence, "fault", &response);
    let attempted = fixture.provider.calls.load(Ordering::SeqCst) - before;
    if entry == Entry::ProxyNoOwner || category == 2 {
        assert_eq!(attempted, 0);
    } else {
        assert!(
            (1..=6).contains(&attempted),
            "unexpected provider dispatches: {attempted}"
        );
        if fault == Fault::Hung {
            tokio::time::timeout(
                Duration::from_secs(1),
                fixture.provider.gate.reached.notified(),
            )
            .await
            .expect("hung endpoint must actually be reached");
        }
        if fault == Fault::Delayed {
            assert!(
                elapsed >= DELAY,
                "delayed response returned after {elapsed:?}"
            );
        }
    }
    if matches!(entry, Entry::CookieRefresh | Entry::ProxyRefresh) && category == 0 {
        assert_eq!(fixture.provider.token_calls.load(Ordering::SeqCst), 1);
    }
    if entry == Entry::ProxyExpiredKeys && category == 0 {
        assert_eq!(
            fixture.provider.jwks_calls.load(Ordering::SeqCst),
            keys_before + 1
        );
    }
    *fixture.provider.reply.write().await = None;
    if fault == Fault::Hung {
        fixture.provider.gate.release.notify_waiters();
    }

    if fault == Fault::LongBackoff {
        assert_eq!(attempted, live_checks(entry));
        let before = fixture.provider.calls.load(Ordering::SeqCst);
        let (response, _) = bounded_request(&fixture, kind).await;
        check(
            &fixture, entry, fault, kind, evidence, "cooldown", &response,
        );
        assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), before);
        advance_idle(LONG_BACKOFF).await;
    }
    if entry == Entry::ProxyExpiredKeys && fault != Fault::Delayed {
        let before = fixture.provider.calls.load(Ordering::SeqCst);
        let keys_before = fixture.provider.jwks_calls.load(Ordering::SeqCst);
        let (response, _) = bounded_request(&fixture, kind).await;
        check(
            &fixture,
            entry,
            fault,
            kind,
            evidence,
            "JWKS cooldown after clear",
            &response,
        );
        assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), before);
        assert_eq!(
            fixture.provider.jwks_calls.load(Ordering::SeqCst),
            keys_before
        );
        if fault == Fault::RateLimited {
            advance_idle(RETRY_AFTER).await;
            let (response, _) = bounded_request(&fixture, kind).await;
            check(
                &fixture,
                entry,
                fault,
                kind,
                evidence,
                "JWKS cooldown exceeds Retry-After",
                &response,
            );
            assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), before);
            assert_eq!(
                fixture.provider.jwks_calls.load(Ordering::SeqCst),
                keys_before
            );
            advance_idle(Duration::from_secs(3)).await;
        } else {
            advance_idle(Duration::from_secs(5)).await;
        }
    }
    recover(&fixture, entry, fault, kind, evidence).await;
    if fault == Fault::LongBackoff {
        assert_eq!(
            fixture.provider.calls.load(Ordering::SeqCst) - before,
            2 * live_checks(entry)
        );
    }
    if entry.retains_cooldown() && fault == Fault::RateLimited {
        // Two live attempts were throttled. The next caller waits for the
        // retained floor before its single fresh check can authorize work.
        assert_eq!(attempted, 2 * live_checks(entry));
        let arrivals = fixture.provider.arrivals.lock().unwrap();
        for path in ["/introspect", "/userinfo"] {
            let times: Vec<_> = arrivals
                .iter()
                .filter_map(|(endpoint, at)| (endpoint == path).then_some(*at))
                .collect();
            if entry == Entry::DirectJwt && path == "/userinfo" {
                assert!(times.is_empty());
            } else {
                assert_eq!(times.len(), 3, "{entry:?} {path}");
                for pair in times.windows(2) {
                    assert!(pair[1] - pair[0] >= RETRY_AFTER, "early dispatch to {path}");
                }
            }
        }
    }
    if category == 2 {
        recover(&fixture, entry, fault, Kind::Read, evidence).await;
    }
}

fn live_checks(entry: Entry) -> usize {
    if entry == Entry::DirectJwt {
        1
    } else {
        2
    }
}

async fn bounded_request(
    fixture: &fixtures::Fixture,
    kind: Kind,
) -> ((StatusCode, HeaderMap, Value), Duration) {
    let started = std::time::Instant::now();
    let response = tokio::time::timeout(Duration::from_secs(3), fixture.request(kind))
        .await
        .expect("auth response must finish before 3s without caller cancellation");
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(3),
        "auth response took {elapsed:?}"
    );
    (response, elapsed)
}

async fn recover(
    fixture: &fixtures::Fixture,
    entry: Entry,
    fault: Fault,
    kind: Kind,
    evidence: bool,
) {
    let prior_entered = fixture.entered.load(Ordering::SeqCst);
    let prior_writes = fixture.writes.load(Ordering::SeqCst);
    let before = fixture.provider.calls.load(Ordering::SeqCst);
    let (response, _) = bounded_request(fixture, kind).await;
    if entry == Entry::ReadProof && kind != Kind::Read {
        check(fixture, entry, fault, kind, evidence, "recovery", &response);
        assert_eq!(fixture.entered.load(Ordering::SeqCst), prior_entered);
        assert_eq!(fixture.writes.load(Ordering::SeqCst), prior_writes);
        assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), before);
    } else {
        assert_eq!(
            response.0,
            StatusCode::OK,
            "recovery {entry:?}/{fault:?}/{kind:?}: {:?}",
            response.2
        );
        assert_eq!(fixture.entered.load(Ordering::SeqCst), prior_entered + 1);
        assert_eq!(
            fixture.writes.load(Ordering::SeqCst),
            prior_writes + usize::from(kind != Kind::Read)
        );
        assert!(response.2.get("code").is_none());
        assert!(response.2.get("retryable").is_none());
        assert!(!response.1.contains_key(header::RETRY_AFTER));
        assert!(!response.1.contains_key("cma-create-attempt"));
        if entry == Entry::ProxyNoOwner {
            assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), before);
        }
    }
    log(
        entry,
        fault,
        kind,
        evidence,
        "first eligible recovery",
        &response,
    );
}
fn check(
    f: &fixtures::Fixture,
    entry: Entry,
    fault: Fault,
    kind: Kind,
    evidence: bool,
    phase: &str,
    response: &(StatusCode, HeaderMap, Value),
) {
    let category = category(entry, fault, kind);
    let (status, headers, body) = response;
    if !status.is_success() {
        assert_eq!(body["status"], status.as_u16());
    }
    match category {
        0 | 1 => {
            assert_eq!(*status, StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(
                body["code"],
                if category == 0 {
                    "identity_unavailable"
                } else {
                    "resource_request_unavailable"
                }
            );
            assert_eq!(body["retryable"], true);
            assert_eq!(headers[header::CONTENT_TYPE], "application/problem+json");
            assert_eq!(headers[header::CACHE_CONTROL], "no-store");
            let delay: u64 = headers[header::RETRY_AFTER]
                .to_str()
                .unwrap()
                .parse()
                .unwrap();
            if entry == Entry::ProxyExpiredKeys {
                assert!((1..=5).contains(&delay));
                if phase == "fault" && fault != Fault::Hung {
                    assert_eq!(delay, 5);
                }
            } else if phase == "fault" {
                let expected = match fault {
                    Fault::RateLimited => RETRY_AFTER.as_secs(),
                    Fault::LongBackoff => LONG_BACKOFF.as_secs(),
                    _ => 3,
                };
                assert_eq!(delay, expected);
            } else {
                assert!(delay > 0);
            }
            assert_eq!(
                headers.get_all("cma-create-attempt").iter().count(),
                usize::from(category == 0 && kind == Kind::Create && evidence)
            );
            if category == 0 && kind == Kind::Create && evidence {
                assert_eq!(headers["cma-create-attempt"], "not-admitted-v1");
            }
            assert_eq!(f.entered.load(Ordering::SeqCst), 0);
            assert_eq!(f.writes.load(Ordering::SeqCst), 0);
        }
        2 => {
            assert_eq!(*status, StatusCode::FORBIDDEN);
            assert_eq!(body["code"], "resource_request_unsupported");
            assert!(body.get("retryable").is_none());
            assert!(!headers.contains_key(header::RETRY_AFTER));
            assert!(!headers.contains_key("cma-create-attempt"));
            assert_eq!(f.entered.load(Ordering::SeqCst), 0);
            assert_eq!(f.writes.load(Ordering::SeqCst), 0);
        }
        _ => {
            assert_eq!(*status, StatusCode::OK);
            assert!(body.get("code").is_none());
            assert!(body.get("retryable").is_none());
            assert!(!headers.contains_key(header::RETRY_AFTER));
            assert_eq!(f.entered.load(Ordering::SeqCst), 1);
            assert_eq!(
                f.writes.load(Ordering::SeqCst),
                usize::from(kind != Kind::Read)
            );
            assert!(!headers.contains_key("cma-create-attempt"));
        }
    }
    log(entry, fault, kind, evidence, phase, response);
}
fn log(
    entry: Entry,
    fault: Fault,
    kind: Kind,
    evidence: bool,
    phase: &str,
    response: &(StatusCode, HeaderMap, Value),
) {
    println!(
        "{}",
        json!({"cell":format!("{entry:?}/{fault:?}/{kind:?}/{}", if evidence {1} else {2}),
        "evidence_enabled":evidence,"phase":phase,"status":response.0.as_u16(),
        "code":response.2.get("code"),"retryable":response.2.get("retryable"),
        "retry_after":response.1.get(header::RETRY_AFTER).map(|value| value.to_str().unwrap()),
        "create_attempt":response.1.get("cma-create-attempt").map(|value| value.to_str().unwrap())})
    );
}
