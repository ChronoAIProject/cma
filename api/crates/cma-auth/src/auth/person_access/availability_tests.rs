use super::*;
use crate::access_gap::BindingOffer;

const CREATE: &str = "/api/v1/agents";
const MESSAGE: &str = "/api/v1/responses";

fn routes(f: &Fixture) -> Router {
    let admitted = || async { (StatusCode::OK, axum::Json(json!({"accepted":true}))) };
    Router::new()
        .route(CREATE, post(admitted))
        .route(MESSAGE, post(admitted))
        .route("/api/v1/agent-lifecycle/{id}", axum::routing::get(admitted))
        .layer(axum::middleware::from_fn_with_state(
            f.auth.clone(),
            crate::auth::attach_subject,
        ))
}

async fn ordinary(app: &Router, path: &str, proxy: bool, attempt: u8) {
    let (status, body) = if proxy {
        signed_post(
            app,
            path,
            &assertion(&format!("submission-{attempt}"), Some("session")),
            "{}",
        )
        .await
    } else {
        submit(app, path, &access_token(&[], &[], true, attempt), "{}").await
    };
    assert_eq!(status, StatusCode::OK, "{path} {proxy} {body}");
    assert_eq!(body, json!({"accepted":true}));
}

async fn until(mut observed: impl FnMut() -> bool) {
    let start = std::time::Instant::now();
    while !observed() {
        assert!(start.elapsed() < Duration::from_secs(5));
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn submissions_without_a_confirmed_offer_keep_their_response_and_issuer_reads() {
    // Fresh signing keys, loaded issuer metadata, no stored sign-in.
    // The two cases with a silent issuer cover both sides of the question deadline.
    for (reply, pending) in [
        (None, false),
        (Some((403, r#"{"error":"exchange_not_allowed"}"#)), false),
        (Some((404, "")), false),
        (Some((405, "")), false),
        (Some((429, "")), false),
        (Some((503, "")), false),
        (Some((400, "{")), false),
        (Some((0, "")), true),
        (Some((0, "")), false),
    ] {
        for path in [CREATE, MESSAGE] {
            // Introspection, signing keys, userinfo, token exchange, service list.
            for (proxy, issuer, subjects) in
                [(false, (1, 0, 0, 0, 0), 0), (true, (0, 1, 0, 0, 0), 1)]
            {
                let f = Fixture::unprobed(vec![], proxy).await;
                assert!(!f.auth.key_access_offered());
                if let Some((status, body)) = reply {
                    f.calls.lock().unwrap().probe_reply = Some((status, body.into()));
                    f.auth.start_access_probe();
                    until(|| f.calls.lock().unwrap().probes == 1).await;
                    if status == 0 && !pending {
                        tokio::time::pause();
                        tokio::time::advance(Duration::from_secs(3)).await;
                        tokio::time::resume();
                    }
                    if !pending {
                        until(|| Arc::strong_count(&f.auth) == 1).await;
                    }
                }
                assert!(!f.auth.key_access_offered());
                let before = f.calls.lock().unwrap().probes;
                ordinary(&routes(&f), path, proxy, 3).await;
                let calls = f.calls.lock().unwrap();
                assert_eq!(calls.probes, before);
                assert_eq!(
                    (
                        calls.introspections,
                        calls.signing_key_reads,
                        calls.verification_reads,
                        calls.exchanges,
                        calls.service_reads
                    ),
                    issuer,
                    "{reply:?} {path} {proxy}"
                );
                assert!(calls.posts.is_empty() && calls.returns.is_empty());
                let reads = f.observed.reads.lock().unwrap();
                assert_eq!(
                    reads.iter().filter(|(name, _)| *name == "subject").count(),
                    subjects
                );
                assert!(!reads
                    .iter()
                    .any(|(name, _)| matches!(*name, "waiting" | "access_mark")));
            }
        }
    }
}

#[tokio::test]
async fn polling_without_an_offer_skips_the_waiting_operation_and_access_mark() {
    for proxy in [false, true] {
        let f = Fixture::unprobed(vec![], proxy).await;
        let mut req = Request::builder().uri("/api/v1/agent-lifecycle/waiting");
        req = if proxy {
            req.header(
                crate::auth::nyxid_proxy::HEADER,
                assertion("read", Some("session")),
            )
        } else {
            req.header(
                header::AUTHORIZATION,
                format!("Bearer {}", personal_token()),
            )
        };
        let response = routes(&f)
            .oneshot(req.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(
            read_response(response).await,
            (StatusCode::OK, json!({"accepted":true}))
        );
        let reads = f.observed.reads.lock().unwrap();
        assert!(!reads
            .iter()
            .any(|(name, _)| matches!(*name, "waiting" | "access_mark")));
        assert!(f.calls.lock().unwrap().posts.is_empty());
    }
}

#[tokio::test]
async fn an_offer_allows_one_binding_and_an_endpoint_refusal_stops_the_next_attempt() {
    for path in [CREATE, MESSAGE] {
        for proxy in [false, true] {
            for (status, body) in [
                (201, success("initial").to_string()),
                (403, json!({"error":"exchange_not_allowed"}).to_string()),
                (404, String::new()),
                (405, String::new()),
            ] {
                let f = Fixture::unprobed(vec![(status, body)], proxy).await;
                assert_eq!(f.auth.probe_key_access().await, BindingOffer::Offered);
                assert!(f.auth.key_access_offered());
                let app = routes(&f);
                ordinary(&app, path, proxy, 4).await;
                assert_eq!(f.calls.lock().unwrap().posts.len(), 1);
                assert_eq!(f.auth.key_access_offered(), status == 201);
                if status != 201 {
                    assert!(f.auth.access_offer.off());
                    ordinary(&app, path, proxy, 5).await;
                }
                let calls = f.calls.lock().unwrap();
                assert_eq!(calls.posts.len(), 1);
                assert_eq!(calls.probes, 1);
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn one_server_probes_immediately_then_once_per_round_even_after_a_fault() {
    let f = Fixture::unprobed(vec![], false).await;
    assert_eq!(f.calls.lock().unwrap().probes, 0);
    f.auth.start_access_probe();
    f.auth.start_access_probe();
    let worker = f.auth.access_offer.worker();
    let completed = |n| f.calls.lock().unwrap().probes == n && Arc::strong_count(&f.auth) == 1;
    until(|| completed(1)).await;
    assert!(f.auth.key_access_offered());
    for (previous, status, body, offered) in [
        (1, 503, "", true),
        (2, 403, r#"{"error":"exchange_not_allowed"}"#, false),
        (3, 400, r#"{"error":"invalid_request"}"#, true),
    ] {
        f.calls.lock().unwrap().probe_reply = Some((status, body.into()));
        tokio::time::advance(Duration::from_secs(294)).await;
        tokio::task::yield_now().await;
        assert!(completed(previous));
        tokio::time::advance(Duration::from_secs(6)).await;
        until(|| completed(previous + 1)).await;
        assert_eq!(f.auth.key_access_offered(), offered);
        assert_eq!(f.auth.access_offer.off(), !offered);
    }
    let server = Arc::downgrade(&f.auth);
    drop(f);
    assert!(server.upgrade().is_none());
    until(|| worker.is_finished()).await;
}

#[tokio::test]
async fn ambiguous_answers_never_replace_a_definite_offer_or_refusal() {
    for known in [FetchAnswer::Fetched, FetchAnswer::NotOffered] {
        let f = Fixture::unprobed(vec![], false).await;
        f.auth.access_offer.observe(known);
        for (status, body) in [(400, "{"), (403, "{}"), (401, ""), (429, ""), (500, "")] {
            f.calls.lock().unwrap().probe_reply = Some((status, body.into()));
            f.auth.refresh_access_offer().await;
            assert_eq!(f.auth.key_access_offered(), known == FetchAnswer::Fetched);
            assert_eq!(f.auth.access_offer.off(), known == FetchAnswer::NotOffered);
        }
    }
}

#[tokio::test]
async fn an_expired_handle_is_preserved_across_a_provider_refusal() {
    for known_off in [true, false] {
        let f = Fixture::configured(vec![], true).await;
        f.auth
            .publish_access(&request(), None, f.fetch().await)
            .await
            .unwrap();
        let row = expire(&f).await;
        f.calls.lock().unwrap().refuse_handle = true;
        if known_off {
            f.auth.access_offer.observe(FetchAnswer::NotOffered);
        }
        let app = routes(&f);
        ordinary(&app, CREATE, false, 7).await;
        ordinary(&app, MESSAGE, true, 8).await;
        assert!(f.auth.key_access_off());
        assert!(f
            .auth
            .delegated_credential_for(&row.subject)
            .await
            .unwrap()
            .is_none());
        assert_eq!(f.auth.probe_key_access().await, BindingOffer::Off);
        let (status, body) = signed_post(
            &super::press_tests::routes(&f),
            "/api/v1/nyxid-access",
            &assertion("press", Some("session")),
            "",
        )
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["code"], "identity_unavailable");
        let current = f.store.subject(&row.subject).await.unwrap().unwrap();
        assert_eq!(current.access_handle, row.access_handle);
        assert_eq!(current.token_generation, row.token_generation);
        assert!(current.refresh_lease.is_none());
        let calls = f.calls.lock().unwrap();
        assert_eq!(
            (calls.probes, calls.posts.len(), calls.exchanges),
            (0, 1, usize::from(!known_off))
        );
    }
}

#[tokio::test]
async fn a_due_handle_renews_without_a_binding_request_unless_the_application_is_off() {
    for off in [false, true] {
        let f = Fixture::configured(vec![], true).await;
        f.auth
            .publish_access(&request(), None, f.fetch().await)
            .await
            .unwrap();
        let row = expire(&f).await;
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(601)).await;
        tokio::time::resume();
        assert!(!f.auth.key_access_offered() && !f.auth.key_access_off());
        if off {
            f.auth.access_offer.observe(FetchAnswer::NotOffered);
        }
        let before = f.calls.lock().unwrap().posts.len();
        ordinary(&routes(&f), CREATE, true, 9).await;
        let token = f.auth.delegated_credential_for(&row.subject).await.unwrap();
        assert_eq!(token.is_some(), !off);
        let calls = f.calls.lock().unwrap();
        assert_eq!(calls.probes, 0);
        assert_eq!(calls.posts.len(), before);
        assert_eq!(calls.exchanges, usize::from(!off));
    }
}

#[tokio::test]
async fn a_signed_press_can_establish_the_first_offer() {
    let f = Fixture::unprobed(vec![], true).await;
    let (status, _) = signed_post(
        &super::press_tests::routes(&f),
        "/api/v1/nyxid-access",
        &assertion("first", Some("session")),
        "",
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(f.auth.key_access_offered());
    let calls = f.calls.lock().unwrap();
    assert_eq!((calls.probes, calls.posts.len()), (0, 1));
}

#[tokio::test]
async fn contradictory_application_refusal_during_binding_keeps_the_offer_for_another_person() {
    let reply = json!({"error":"exchange_not_allowed", "refresh_token":"unexpected"});
    let f = Fixture::new(vec![(403, reply.to_string())]).await;
    assert!(f.auth.key_access_offered());
    let first = ask(&f.auth, &request().subject, Evidence::Bearer("own-token")).await;
    assert!(f.auth.key_access_offered());
    assert_eq!(first.answer, FetchAnswer::Unclear);
    assert!(first.access.is_none());
    let other = SubjectId::new("another");
    let next = ask(&f.auth, &other, Evidence::Bearer("another-token")).await;
    assert_eq!(next.answer, FetchAnswer::Fetched);
    assert_eq!(f.calls.lock().unwrap().posts.len(), 2);
}
