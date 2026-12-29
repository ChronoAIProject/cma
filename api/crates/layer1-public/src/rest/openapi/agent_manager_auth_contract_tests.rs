use super::*;

#[tokio::test]
async fn focused_discovery_explains_bearer_eligibility_and_credential_bound_recovery() {
    let response = crate::rest::router()
        .oneshot(
            Request::get("/agent-manager/openapi.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "application/json");
    let body = to_bytes(response.into_body(), 8 * 1024 * 1024)
        .await
        .unwrap();
    let focused: Value = serde_json::from_slice(&body).unwrap();
    let description = focused["info"]["description"].as_str().unwrap();
    for fragment in [
        "ordinary NyxID Agent Key",
        "purpose=general",
        "Authorization Code",
        "PKCE (S256)",
        "CMA OAuth resource",
        "`proxy`",
        "`authenticated: true`",
        "`api_commands: true`",
        "independent direct bearer commands",
        "resource ACL",
        "renewable owner delegation",
        "original credential",
        "credential namespace",
        "exact payload",
        "Idempotency-Key",
        "both turns",
        "read-only recovery",
        "do not automatically resend",
    ] {
        assert!(description.contains(fragment), "missing {fragment}");
    }
    let mut remaining = description;
    for milestone in [
        "GET /auth/session",
        "GET /api/v1/agents/{id}",
        "POST /api/v2/agents/{agent_id}/responses",
        "GET /api/v2/responses/{response_id}",
        "GET /api/v2/commands/{command_id}",
    ] {
        remaining = remaining
            .split_once(milestone)
            .unwrap_or_else(|| panic!("missing or misplaced {milestone}"))
            .1;
    }
    let full = full();
    for (path, method) in [
        ("/api/v1/agents/{id}", "get"),
        ("/api/v2/agents/{agent_id}/responses", "post"),
        ("/api/v2/responses/{response_id}", "get"),
        ("/api/v2/commands/{command_id}", "get"),
    ] {
        let operation = &focused["paths"][path][method];
        assert_eq!(operation, &full["paths"][path][method]);
        assert!(
            !operation["security"].as_array().unwrap().is_empty(),
            "{path}"
        );
    }
}

#[test]
fn both_contracts_explain_how_to_follow_the_original_service_request() {
    for contract in [full(), document()] {
        let description = contract["info"]["description"].as_str().unwrap();
        for fragment in [
            "model_credits_management_url",
            "GET /auth/service-authorization",
            "unsupported_credential",
            "management_url",
            "POST /auth/service-authorization/start",
            "skill_catalog",
            "previous `owner_url` unchanged",
            "authorization_changed",
            "authorization_required",
            "authorization_unknown",
            "Only `authorized` confirms all requested services",
        ] {
            assert!(description.contains(fragment), "missing {fragment}");
        }
    }
}
