use super::*;
use crate::replicas::{drain::PATH as DRAIN, operator_auth::MAX_CHALLENGES};

#[tokio::test]
async fn challenges_reject_forwarding_and_auth_failures_with_secret_free_audits() {
    let keys = keys();
    let a = drain(keys.clone());
    let (unresolved, execution) = unresolved(keys.clone(), Ok(serde_json::json!({})));
    for (target, router) in [(DRAIN, a.router(true)), (PATH, unresolved)] {
        let path = format!("{target}/challenge");
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let raw = challenge_request(&keys, ORIGIN, target, now).unwrap();
        for header in FORWARDED {
            for value in [CANARY, ""] {
                let mut req = request(&path, &raw, b"");
                req.headers_mut().insert(
                    axum::http::HeaderName::from_bytes(header.as_bytes()).unwrap(),
                    value.parse().unwrap(),
                );
                let (logs, response) = captured(&router, req).await;
                assert_eq!(response.status(), StatusCode::FORBIDDEN);
                assert_audit(
                    &logs,
                    &response,
                    &path,
                    "challenge",
                    "none",
                    "rejected_forwarded",
                    &[&raw],
                );
            }
        }
        for cause in [
            "missing",
            "malformed",
            "public",
            "body",
            "scope",
            "expired",
            "origin",
            "oversized",
            "ticket",
        ] {
            let token = match cause {
                "malformed" => CANARY.into(),
                "scope" => challenge_request(&keys, ORIGIN, "/other", now).unwrap(),
                "expired" => challenge_request(&keys, ORIGIN, target, now - 25).unwrap(),
                "origin" => challenge_request(&keys, "https://other.invalid", target, now).unwrap(),
                "oversized" => "x".repeat(4097),
                "ticket" => sign(&router, &keys, target, b"").await,
                _ => raw.clone(),
            };
            let mut req = request(
                &path,
                &token,
                if cause == "body" {
                    CANARY.as_bytes()
                } else {
                    b""
                },
            );
            if cause == "missing" {
                req.headers_mut().remove("authorization");
            }
            if cause == "public" {
                req.extensions_mut().insert(ConnectInfo(
                    "192.0.2.1:42000".parse::<SocketAddr>().unwrap(),
                ));
            }
            let (logs, response) = captured(&router, req).await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{cause}");
            assert_audit(
                &logs,
                &response,
                &path,
                "challenge",
                "none",
                "rejected_auth",
                &[&token],
            );
        }
        let (logs, response) = captured(&router, request(&path, &raw, b"")).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_audit(
            &logs,
            &response,
            &path,
            "challenge",
            "3",
            "allowed",
            &[&raw],
        );
        assert_eq!(response.headers()["cache-control"], "no-store");
    }
    assert!(!a.is_draining());
    assert!(execution.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn unauthenticated_challenges_cannot_fill_capacity_and_authenticated_capacity_fails_closed() {
    let keys = keys();
    let a = drain(keys.clone());
    let (unresolved, execution) = unresolved(keys.clone(), Ok(serde_json::json!({})));
    for (target, router, body, accepted) in [
        (DRAIN, a.router(true), vec![], StatusCode::NO_CONTENT),
        (PATH, unresolved, command("list"), StatusCode::OK),
    ] {
        let path = format!("{target}/challenge");
        for _ in 0..=MAX_CHALLENGES {
            let response = router
                .clone()
                .oneshot(request(&path, CANARY, b""))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        }
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let raw = challenge_request(&keys, ORIGIN, target, now).unwrap();
        let first = challenge(&router, &keys, target).await;
        let mut nonces = std::collections::HashSet::from([first.challenge]);
        for _ in 1..MAX_CHALLENGES {
            let issued = challenge(&router, &keys, target).await;
            assert!(nonces.insert(issued.challenge));
            assert_eq!(issued.incarnation, first.incarnation);
        }
        let (logs, response) = captured(&router, request(&path, &raw, b"")).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_audit(
            &logs,
            &response,
            &path,
            "challenge",
            "none",
            "rejected_auth",
            &[&raw],
        );
        let token = ticket_v2(&keys, ORIGIN, target, &body, now, &first).unwrap();
        let (_, response) = captured(&router, request(target, &token, &body)).await;
        assert_eq!(response.status(), accepted);
        let (_, response) = captured(&router, request(target, &token, &body)).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let (_, response) = captured(&router, request(&path, &raw, b"")).await;
        assert_eq!(response.status(), StatusCode::OK);
    }
    assert!(a.is_draining());
    assert_eq!(execution.calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn disabled_drain_has_no_challenge_route() {
    let control = drain(keys());
    let (_, response) = captured(
        &control.router(false),
        request(crate::replicas::drain::CHALLENGE_PATH, CANARY, b""),
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert!(!control.is_draining());
}
