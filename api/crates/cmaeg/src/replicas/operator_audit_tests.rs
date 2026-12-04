use super::*;

#[tokio::test]
async fn operator_drain_audits_auth_refusals_without_secrets() {
    let control = drain(keys());
    let path = crate::replicas::drain::PATH;
    let logs = Logs::default();
    let response = control
        .router(true)
        .oneshot(request(path, CANARY, CANARY.as_bytes()))
        .with_subscriber(logs.subscriber())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_audit(
        &logs,
        &response,
        path,
        "drain",
        "none",
        "rejected_auth",
        &[],
    );
}

#[tokio::test]
async fn operator_audit_records_all_commands_statuses_and_fresh_correlations() {
    let keys = keys();
    let (router, execution) = unresolved(keys.clone(), Ok(serde_json::json!({"ok":true})));
    let mut ids = std::collections::BTreeSet::new();
    for action in ["list", "dry_run", "apply", "audit"] {
        let body = command(action);
        let token = sign(&router, &keys, PATH, &body).await;
        let (logs, response) = captured(&router, request(PATH, &token, &body)).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["cache-control"], "no-store");
        let id = assert_audit(&logs, &response, PATH, action, "3", "allowed", &[&token]);
        assert!(ids.insert(id));
        assert_eq!(
            execution.calls.lock().unwrap().pop(),
            Some((action.into(), 3))
        );
        let (logs, response) = captured(&router, request(PATH, &token, &body)).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let id = assert_audit(
            &logs,
            &response,
            PATH,
            "unknown",
            "none",
            "rejected_auth",
            &[&token],
        );
        assert!(ids.insert(id));
    }
    let control = drain(keys.clone());
    let path = crate::replicas::drain::PATH;
    let token = sign(&control.router(true), &keys, path, b"").await;
    let (logs, response) = captured(&control.router(true), request(path, &token, b"")).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert!(control.is_draining());
    assert!(ids.insert(assert_audit(
        &logs,
        &response,
        path,
        "drain",
        "3",
        "allowed",
        &[&token]
    )));
}

#[tokio::test]
async fn operator_audit_records_invalid_payloads_and_actions_without_body_leakage() {
    let keys = keys();
    let (router, execution) = unresolved(keys.clone(), Ok(serde_json::json!({})));
    for (body, action) in [
        (CANARY.as_bytes().to_vec(), "unknown"),
        (command(CANARY), "unknown"),
        (br#"{"action":"apply"}"#.to_vec(), "apply"),
        (
            br#"{"action":"list","audit":"unexpected"}"#.to_vec(),
            "list",
        ),
        (
            br#"{"action":"list","extra":"unexpected"}"#.to_vec(),
            "unknown",
        ),
    ] {
        let token = sign(&router, &keys, PATH, &body).await;
        let (logs, response) = captured(&router, request(PATH, &token, &body)).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_audit(
            &logs,
            &response,
            PATH,
            action,
            "3",
            "rejected_invalid_request",
            &[&token],
        );
    }
    assert!(execution.calls.lock().unwrap().is_empty());
    let control = drain(keys.clone());
    let path = crate::replicas::drain::PATH;
    let token = sign(&control.router(true), &keys, path, CANARY.as_bytes()).await;
    let (logs, response) = captured(
        &control.router(true),
        request(path, &token, CANARY.as_bytes()),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(!control.is_draining());
    assert_audit(
        &logs,
        &response,
        path,
        "drain",
        "3",
        "rejected_invalid_request",
        &[&token],
    );
}

#[tokio::test]
async fn operator_audit_records_ticket_scope_peer_and_missing_auth_refusals() {
    let keys = keys();
    let (router, execution) = unresolved(keys.clone(), Ok(serde_json::json!({})));
    let control = drain(keys.clone());
    for (path, router, body, action) in [
        (PATH, router, command("list"), "unknown"),
        (
            crate::replicas::drain::PATH,
            control.router(true),
            vec![],
            "drain",
        ),
    ] {
        for cause in [
            "missing",
            "malformed",
            "scope",
            "body",
            "expired",
            "origin",
            "peer",
        ] {
            let now = time::OffsetDateTime::now_utc().unix_timestamp();
            let challenge = challenge(&router, &keys, path).await;
            let token = ticket_v2(
                &keys,
                if cause == "origin" {
                    "https://other.invalid"
                } else {
                    ORIGIN
                },
                if cause == "scope" { "/other" } else { path },
                if cause == "body" { b"changed" } else { &body },
                if cause == "expired" { now - 26 } else { now },
                &challenge,
            )
            .unwrap();
            let mut req = request(
                path,
                if cause == "malformed" { CANARY } else { &token },
                &body,
            );
            if cause == "missing" {
                req.headers_mut().remove("authorization");
            }
            if cause == "peer" {
                req.extensions_mut().insert(ConnectInfo(
                    "192.0.2.1:42000".parse::<SocketAddr>().unwrap(),
                ));
            }
            let (logs, response) = captured(&router, req).await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{cause}");
            // Assert the socket address, never a caller supplied forwarding value.
            if cause == "peer" {
                assert!(logs.text().contains("\"peer_ip\":\"192.0.2.1\""));
            } else {
                assert!(logs.text().contains("\"peer_ip\":\"10.1.2.3\""));
            }
            assert_audit(
                &logs,
                &response,
                path,
                action,
                "none",
                "rejected_auth",
                &[&token],
            );
        }
    }
    assert!(execution.calls.lock().unwrap().is_empty());
    assert!(!control.is_draining());
}

#[tokio::test(start_paused = true)]
async fn operator_audit_records_internal_errors_conflicts_and_timeouts() {
    let keys = keys();
    for action in ["list", "dry_run", "apply", "audit"] {
        for (error, status, outcome, stall) in [
            (
                Error::Unavailable,
                StatusCode::SERVICE_UNAVAILABLE,
                "failed_internal",
                false,
            ),
            (
                Error::Corrupt,
                StatusCode::CONFLICT,
                "rejected_invalid_request",
                false,
            ),
            (
                Error::Unavailable,
                StatusCode::SERVICE_UNAVAILABLE,
                "failed_internal",
                true,
            ),
        ] {
            let (_, mut execution) = unresolved(keys.clone(), Err(error));
            execution.stall = stall;
            let router = execution_router(execution);
            let body = command(action);
            let token = sign(&router, &keys, PATH, &body).await;
            let (logs, response) = captured(&router, request(PATH, &token, &body)).await;
            assert_eq!(response.status(), status);
            assert_audit(&logs, &response, PATH, action, "3", outcome, &[&token]);
        }
    }
}

#[tokio::test]
async fn operator_audit_preserves_legacy_ticket_key_ids_and_retries() {
    let keys = keys();
    let (router, _) = unresolved(keys.clone(), Ok(serde_json::json!({})));
    let control = drain(keys.clone());
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let body = command("list");
    let unresolved_token = ticket(&keys, ORIGIN, 8090, &body, now).unwrap();
    let drain_token = crate::replicas::drain::ticket(&keys, 8090, ORIGIN, now).unwrap();
    for (path, router, body, token, action, status) in [
        (PATH, router, body, unresolved_token, "list", StatusCode::OK),
        (
            crate::replicas::drain::PATH,
            control.router(true),
            vec![],
            drain_token,
            "drain",
            StatusCode::NO_CONTENT,
        ),
    ] {
        for _ in 0..2 {
            let mut req = request(path, &token, &body);
            req.extensions_mut().insert(ConnectInfo(
                "127.0.0.1:42000".parse::<SocketAddr>().unwrap(),
            ));
            let (logs, response) = captured(&router, req).await;
            assert_eq!(response.status(), status);
            assert_audit(&logs, &response, path, action, "3", "allowed", &[&token]);
            assert!(logs.text().contains("\"peer_ip\":\"127.0.0.1\""));
        }
    }
}
