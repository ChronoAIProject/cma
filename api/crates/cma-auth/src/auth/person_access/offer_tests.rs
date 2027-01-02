use super::*;
use crate::access_gap::BindingOffer::{Fault, Off, Offered};

#[tokio::test]
async fn the_empty_application_question_remembers_only_named_or_absent_endpoints() {
    for (status, reply, expected, cached) in [
        (400, r#"{"error":"invalid_request"}"#, Offered, None),
        (
            403,
            r#"{"error":"exchange_not_allowed"}"#,
            Off,
            Some(FetchAnswer::NotOffered),
        ),
        (404, "", Off, Some(FetchAnswer::NotKnown)),
        (405, "not allowed", Off, Some(FetchAnswer::NotKnown)),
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
        let f = Fixture::new(vec![]).await;
        f.calls.lock().unwrap().probe_reply = Some((status, reply.into()));
        assert_eq!(f.auth.probe_key_access().await, expected, "{status}");
        assert_eq!(f.auth.access_refusals.get(), cached);
        assert_eq!(f.auth.probe_key_access().await, expected);
        let calls = f.calls.lock().unwrap();
        assert_eq!(calls.probes, if cached.is_some() { 1 } else { 2 });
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
    let f = Fixture::new(vec![]).await;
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
    assert!(f.auth.access_refusals.get().is_none());
    let f = Fixture::new(vec![]).await;
    f.server.abort();
    while !f.server.is_finished() {
        tokio::task::yield_now().await;
    }
    assert_eq!(f.auth.probe_key_access().await, Fault);
    assert!(f.auth.access_refusals.get().is_none());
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
            let f = Fixture::configured(vec![], proxy).await;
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
        let f = Fixture::configured(vec![], true).await;
        f.sign_in().await;
        {
            let mut calls = f.calls.lock().unwrap();
            calls.expired_sign_in = Some(StatusCode::UNAUTHORIZED);
            calls.probe_reply = Some((status, json!({"error":code}).to_string()));
        }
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
