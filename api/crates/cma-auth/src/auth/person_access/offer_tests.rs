use super::*;
use crate::access_gap::BindingOffer::{Fault, Off, Offered};
use crate::person_access::OfferState;

#[tokio::test]
async fn the_empty_question_retains_only_definite_application_answers() {
    for (status, reply, expected, cached) in [
        (
            400,
            r#"{"error":"invalid_request"}"#,
            Offered,
            Some(OfferState::Offered),
        ),
        (
            403,
            r#"{"error":"exchange_not_allowed"}"#,
            Off,
            Some(OfferState::Off),
        ),
        (404, "", Off, Some(OfferState::Off)),
        (405, "not allowed", Off, Some(OfferState::Off)),
        (401, r#"{"error":"invalid_client"}"#, Off, None),
        (429, "", Fault, None),
        (500, "", Fault, None),
        (503, r#"{"error":"invalid_request"}"#, Fault, None),
        (599, "", Fault, None),
        (400, r#"{"error":"invalid_proof"}"#, Off, None),
        (400, r#"{"error":"INVALID_REQUEST"}"#, Off, None),
        (
            400,
            r#"{"error":"invalid_request","binding_id":"unexpected"}"#,
            Off,
            None,
        ),
        (
            400,
            r#"{"error":"invalid_request","error":"invalid_request"}"#,
            Off,
            None,
        ),
        (400, r#"["invalid_request"]"#, Off, None),
        (403, r#"{"error":"unrecognized"}"#, Off, None),
        (403, "{", Off, None),
        (201, "{}", Off, None),
        (307, "", Off, None),
    ] {
        let f = Fixture::unprobed(vec![], false).await;
        f.calls.lock().unwrap().probe_reply = Some((status, reply.into()));
        assert_eq!(f.auth.probe_key_access().await, expected, "{status}");
        assert_eq!(
            f.auth.key_access_offered(),
            cached == Some(OfferState::Offered)
        );
        assert_eq!(f.auth.access_offer.off(), cached == Some(OfferState::Off));
        assert_eq!(f.auth.probe_key_access().await, expected);
        let calls = f.calls.lock().unwrap();
        assert_eq!(
            calls.probes,
            if cached == Some(OfferState::Off) {
                1
            } else {
                2
            }
        );
        assert!(
            calls.proof_headers.is_empty() && calls.posts.is_empty() && calls.returns.is_empty()
        );
        assert_eq!(
            (
                calls.signing_key_reads,
                calls.exchanges,
                calls.service_reads
            ),
            (0, 0, 0)
        );
    }
}

#[tokio::test]
async fn a_stalled_question_has_one_two_second_budget_and_a_lost_connection_is_temporary() {
    let f = Fixture::unprobed(vec![], false).await;
    f.calls.lock().unwrap().probe_reply = Some((0, String::new()));
    let start = tokio::time::Instant::now();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), f.auth.probe_key_access())
            .await
            .unwrap(),
        Fault
    );
    assert!(start.elapsed() >= Duration::from_secs(2));
    assert_eq!(f.calls.lock().unwrap().probes, 1);
    assert!(!f.auth.key_access_offered() && !f.auth.access_offer.off());
    let f = Fixture::unprobed(vec![], false).await;
    f.server.abort();
    while !f.server.is_finished() {
        tokio::task::yield_now().await;
    }
    assert_eq!(f.auth.probe_key_access().await, Fault);
    assert!(!f.auth.key_access_offered() && !f.auth.access_offer.off());
}

#[tokio::test]
async fn a_working_sign_in_adds_no_provider_call_to_either_submission_path() {
    for (route, path) in [
        ("/api/v1/agents", "/api/v1/agents"),
        ("/api/v1/sandboxes", "/api/v1/sandboxes"),
        ("/api/v1/agents/{id}/input", "/api/v1/agents/fixture/input"),
        ("/api/v1/responses", "/api/v1/responses"),
        ("/api/v2/responses", "/api/v2/responses"),
        (
            "/api/v2/agents/{agent_id}/responses",
            "/api/v2/agents/fixture/responses",
        ),
    ] {
        for proxy in [false, true] {
            let f = Fixture::unprobed(vec![], proxy).await;
            f.sign_in().await;
            f.calls.lock().unwrap().probe_reply =
                Some((403, json!({"error":"exchange_not_allowed"}).to_string()));
            let app = Router::new()
                .route(route, post(|| async { StatusCode::ACCEPTED }))
                .layer(axum::middleware::from_fn_with_state(
                    f.auth.clone(),
                    crate::auth::attach_subject,
                ));
            let (status, body) = if proxy {
                signed_post(&app, path, &assertion("working", Some("session")), "{}").await
            } else {
                submit(&app, path, &access_token(&[], &[], true, 6), "{}").await
            };
            assert_eq!(status, StatusCode::ACCEPTED, "{path} {proxy} {body}");
            let calls = f.calls.lock().unwrap();
            assert_eq!(calls.introspections, 1);
            assert_eq!(calls.signing_key_reads, usize::from(proxy));
            assert_eq!(calls.verification_reads, usize::from(proxy));
            assert_eq!(calls.sign_in_reads, usize::from(proxy));
            assert_eq!(
                (calls.probes, calls.exchanges, calls.service_reads),
                (0, 0, 0)
            );
            assert!(calls.posts.is_empty() && calls.returns.is_empty());
        }
    }
}

#[tokio::test]
async fn a_refused_proxy_sign_in_uses_the_original_failure_when_the_exchange_is_not_confirmed() {
    for (status, code) in [
        (403, "exchange_not_allowed"),
        (401, "invalid_client"),
        (503, "temporarily_unavailable"),
    ] {
        let f = Fixture::unprobed(vec![], true).await;
        f.sign_in().await;
        {
            let mut calls = f.calls.lock().unwrap();
            calls.expired_sign_in = Some(StatusCode::UNAUTHORIZED);
            calls.probe_reply = Some((status, json!({"error":code}).to_string()));
        }
        f.auth.probe_key_access().await;
        let app = Router::new()
            .route("/api/v1/agents", post(|| async { StatusCode::ACCEPTED }))
            .layer(axum::middleware::from_fn_with_state(
                f.auth.clone(),
                crate::auth::attach_subject,
            ));
        let (actual, body) = signed_post(
            &app,
            "/api/v1/agents",
            &assertion("refusal", Some("session")),
            "{}",
        )
        .await;
        assert_eq!(actual, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["code"], "store_failed");
        assert_eq!(
            f.auth
                .current_access(&request().subject)
                .await
                .unwrap()
                .renewal(),
            Renewal::SignIn
        );
        let calls = f.calls.lock().unwrap();
        assert_eq!(calls.probes, 1);
        assert_eq!(calls.exchanges, 0);
        assert!(calls.posts.is_empty());
    }
}

#[tokio::test]
async fn an_unused_binding_is_returned_before_the_reply_without_replacing_a_concurrent_refusal() {
    let mut incomplete = success("unused");
    incomplete["limited"] = json!(true);
    let f = Fixture::new(vec![(201, incomplete.to_string())]).await;
    let gate = Arc::new(crate::auth::persistence::test_observer::ReadGate::default());
    f.calls.lock().unwrap().held_return = Some(gate.clone());
    let auth = f.auth.clone();
    let pending = tokio::spawn(async move {
        ask(&auth, &request().subject, Evidence::Identity("assertion")).await
    });
    tokio::time::timeout(Duration::from_secs(3), gate.reached.notified())
        .await
        .unwrap();
    assert!(!pending.is_finished());
    assert!(f.auth.key_access_offered());
    f.check_returns(1);
    f.auth.access_offer.observe(FetchAnswer::NotOffered);
    gate.release.notify_one();
    let reply = pending.await.unwrap();
    assert_eq!(reply.answer, FetchAnswer::Unclear);
    assert!(reply.access.is_none() && f.auth.key_access_off());
    let next = ask(&f.auth, &request().subject, Evidence::Bearer("own-token")).await;
    assert_eq!(next.answer, FetchAnswer::NotOffered);
    assert_eq!(f.calls.lock().unwrap().posts.len(), 1);
}

#[tokio::test]
async fn repeated_issuance_fields_preserve_the_consent_question_and_link() {
    let body = format!(
        r#"{{"error":"consent_required","consent_url":"{LINK}","token_type":"Bearer","token_type":"Bearer"}}"#
    );
    let f = Fixture::new(vec![(409, body)]).await;
    let reply = ask(&f.auth, &request().subject, Evidence::Bearer("own-token")).await;
    assert_eq!(reply.answer, FetchAnswer::ConsentNeeded);
    assert_eq!(reply.consent_url.as_deref(), Some(LINK));
    assert!(reply.access.is_none() && f.auth.key_access_offered());
    assert_eq!(f.calls.lock().unwrap().posts.len(), 1);
    f.check_returns(0);
}

#[tokio::test]
async fn repeated_issuance_fields_cannot_disable_binding() {
    let body = r#"{"error":"exchange_not_allowed","refresh_token":null,"refresh_token":null}"#;
    let f = Fixture::new(vec![(403, body.into())]).await;
    let reply = ask(&f.auth, &request().subject, Evidence::Bearer("own-token")).await;
    assert_eq!(reply.answer, FetchAnswer::Unclear);
    assert!(reply.access.is_none() && f.auth.key_access_offered());
    assert_eq!(f.calls.lock().unwrap().posts.len(), 1);
    f.check_returns(0);
}
