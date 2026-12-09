use super::*;

#[tokio::test]
async fn operator_drain_rejects_all_forwarded_headers_before_consuming_valid_ticket() {
    let keys = keys();
    let path = crate::replicas::drain::PATH;
    for header in FORWARDED {
        let control = drain(keys.clone());
        let token = sign(&control.router(true), &keys, path, b"").await;
        for value in [CANARY, ""] {
            let mut req = request(path, &token, b"");
            req.headers_mut().insert(
                axum::http::HeaderName::from_bytes(header.as_bytes()).unwrap(),
                value.parse().unwrap(),
            );
            let (logs, response) = captured(&control.router(true), req).await;
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{header}");
            assert!(!control.is_draining());
            assert_audit(
                &logs,
                &response,
                path,
                "drain",
                "none",
                "rejected_forwarded",
                &[&token],
            );
            let body = axum::body::to_bytes(response.into_body(), 8192)
                .await
                .unwrap();
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&body).unwrap()["code"],
                "forwarded_operator_request_forbidden"
            );
        }
        let (logs, response) = captured(&control.router(true), request(path, &token, b"")).await;
        assert_eq!(
            response.status(),
            StatusCode::NO_CONTENT,
            "forwarding refusal must not consume nonce"
        );
        assert!(control.is_draining());
        assert_audit(&logs, &response, path, "drain", "3", "allowed", &[&token]);
        let (logs, response) = captured(&control.router(true), request(path, &token, b"")).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_audit(
            &logs,
            &response,
            path,
            "drain",
            "none",
            "rejected_auth",
            &[&token],
        );
    }
}

#[tokio::test]
async fn operator_unresolved_rejects_all_forwarded_headers_before_ticket_or_execution() {
    let keys = keys();
    let (router, execution) = unresolved(keys.clone(), Ok(serde_json::json!({})));
    let body = command("list");
    for header in FORWARDED {
        let token = sign(&router, &keys, PATH, &body).await;
        for value in [CANARY, ""] {
            let mut req = request(PATH, &token, &body);
            req.headers_mut().insert(
                axum::http::HeaderName::from_bytes(header.as_bytes()).unwrap(),
                value.parse().unwrap(),
            );
            let (logs, response) = captured(&router, req).await;
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{header}");
            assert_audit(
                &logs,
                &response,
                PATH,
                "unknown",
                "none",
                "rejected_forwarded",
                &[&token],
            );
            let body = axum::body::to_bytes(response.into_body(), 8192)
                .await
                .unwrap();
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&body).unwrap()["code"],
                "forwarded_operator_request_forbidden"
            );
        }
        assert!(execution.calls.lock().unwrap().is_empty());
        let (logs, response) = captured(&router, request(PATH, &token, &body)).await;
        assert_eq!(
            response.status(),
            StatusCode::OK,
            "forwarding refusal must not consume nonce"
        );
        assert_audit(&logs, &response, PATH, "list", "3", "allowed", &[&token]);
        execution.calls.lock().unwrap().clear();
    }
}

#[tokio::test]
async fn operator_audit_covers_extractor_and_method_refusals_and_forwarding_wins() {
    let keys = keys();
    let (router, execution) = unresolved(keys.clone(), Ok(serde_json::json!({})));
    let control = drain(keys.clone());
    for (path, router, action) in [
        (PATH, router, "unknown"),
        (crate::replicas::drain::PATH, control.router(true), "drain"),
    ] {
        let mut req = request(path, CANARY, b"");
        *req.method_mut() = axum::http::Method::GET;
        let (logs, response) = captured(&router, req).await;
        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
        assert_audit(
            &logs,
            &response,
            path,
            action,
            "none",
            "rejected_invalid_request",
            &[],
        );
        let (logs, response) = captured(
            &router,
            request(path, CANARY, &vec![b'x'; 2 * 1024 * 1024 + 1]),
        )
        .await;
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
        assert_audit(
            &logs,
            &response,
            path,
            action,
            "none",
            "rejected_invalid_request",
            &[],
        );
        let mut req = request(path, CANARY, &vec![b'x'; 2 * 1024 * 1024 + 1]);
        req.headers_mut().insert("via", "".parse().unwrap());
        let (logs, response) = captured(&router, req).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert_audit(
            &logs,
            &response,
            path,
            action,
            "none",
            "rejected_forwarded",
            &[],
        );
    }
    assert!(execution.calls.lock().unwrap().is_empty());
    assert!(!control.is_draining());
}

#[tokio::test]
async fn operator_audit_is_scoped_to_operator_routes() {
    let control = drain(keys());
    let peer_path = "/internal/replicas/peer-fixture";
    let router = control
        .router(true)
        .merge(Router::new().route(peer_path, post(|| async { StatusCode::OK })));
    let mut req = request(peer_path, CANARY, b"");
    req.headers_mut().insert("via", CANARY.parse().unwrap());
    let (logs, response) = captured(&router, req).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(!response.headers().contains_key("x-operator-correlation-id"));
    assert!(logs.text().is_empty());
    assert!(!control.is_draining());
}
