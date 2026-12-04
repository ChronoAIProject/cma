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
    let fixture = fixtures::Fixture::new(entry, evidence).await;
    *fixture.provider.reply.write().await = Some(fault);
    let before = fixture.provider.calls.load(Ordering::SeqCst);
    let keys_before = fixture.provider.jwks_calls.load(Ordering::SeqCst);
    let started = std::time::Instant::now();
    let response = tokio::time::timeout(Duration::from_secs(3), fixture.request(kind))
        .await
        .expect("fault response must finish before 3s without caller cancellation");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{entry:?}/{fault:?}/{kind:?} exceeded the auth response budget: {:?}",
        started.elapsed()
    );
    let category = category(entry, fault, kind);
    check(&fixture, entry, fault, kind, evidence, "fault", response).await;
    if entry == Entry::ProxyNoOwner || category == 2 {
        assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), before);
    }
    if matches!(entry, Entry::CookieRefresh | Entry::ProxyRefresh) && category == 0 {
        assert_eq!(fixture.provider.token_calls.load(Ordering::SeqCst), 1);
    }
    if entry == Entry::ProxyExpiredKeys && category == 0 {
        assert_eq!(
            fixture.provider.jwks_calls.load(Ordering::SeqCst),
            keys_before + 1
        );
        let response = fixture.request(kind).await;
        check(&fixture, entry, fault, kind, evidence, "cooldown", response).await;
        assert_eq!(
            fixture.provider.jwks_calls.load(Ordering::SeqCst),
            keys_before + 1
        );
    }
    *fixture.provider.reply.write().await = None;
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(6)).await;
    tokio::time::resume();
    let prior_entered = fixture.entered.load(Ordering::SeqCst);
    let prior_writes = fixture.writes.load(Ordering::SeqCst);
    let response = fixture.request(kind).await;
    if category == 2 {
        assert_eq!(response.0, StatusCode::FORBIDDEN);
        assert_eq!(fixture.entered.load(Ordering::SeqCst), prior_entered);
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
    }
    log(entry, fault, kind, evidence, "recovery", &response);
}
async fn check(
    f: &fixtures::Fixture,
    entry: Entry,
    fault: Fault,
    kind: Kind,
    evidence: bool,
    phase: &str,
    response: (StatusCode, HeaderMap, Value),
) {
    let category = category(entry, fault, kind);
    let (status, headers, body) = &response;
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
            } else {
                assert_eq!(delay, if fault == Fault::RateLimited { 2 } else { 3 });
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
            assert_eq!(f.entered.load(Ordering::SeqCst), 1);
            assert_eq!(
                f.writes.load(Ordering::SeqCst),
                usize::from(kind != Kind::Read)
            );
            assert!(!headers.contains_key("cma-create-attempt"));
        }
    }
    log(entry, fault, kind, evidence, phase, &response);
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
