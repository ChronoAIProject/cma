use super::*;
use axum::http::StatusCode;

#[test]
fn preferences_owner_route_is_exact_and_patch_only() {
    use axum::http::Method;
    for method in [
        Method::GET,
        Method::HEAD,
        Method::POST,
        Method::PUT,
        Method::DELETE,
        Method::OPTIONS,
        Method::PATCH,
    ] {
        assert_eq!(
            needs_owner("/api/v1/agents/agt-example/preferences", &method),
            method == Method::PATCH
        );
    }
    for path in [
        "/api/v1/agents/agt-example/preferences/extra",
        "/api/v1/agents/agt-example/stop",
        "/api/v1/agents/agt-example",
        "/api/v1/sandboxes/sbx-example/preferences",
    ] {
        assert!(!needs_owner(path, &Method::PATCH), "{path}");
    }
}

#[test]
fn settings_owner_route_is_exact_and_patch_only() {
    use axum::http::Method;
    let path = "/api/v1/agents/agt-example/settings";
    for method in [
        Method::GET,
        Method::HEAD,
        Method::POST,
        Method::PUT,
        Method::DELETE,
        Method::OPTIONS,
        Method::PATCH,
    ] {
        assert_eq!(settings_patch(path, &method), method == Method::PATCH);
        assert!(
            !needs_owner(path, &method),
            "existing routes include {method} {path}"
        );
    }
    for (method, path) in [
        (Method::PATCH, "/api/v1/agents/agt-example/settings/extra"),
        (Method::PATCH, "/api/v1/agents//settings"),
        (Method::PATCH, "/api/v2/agents/agt-example/settings"),
        (Method::POST, "/api/v1/agents/agt-example/stop"),
        (Method::DELETE, "/api/v1/agents/agt-example"),
        (Method::POST, "/api/v1/agents/agt-example/input"),
        (Method::POST, "/api/v1/agents/agt-example/steer"),
        (Method::POST, "/api/v1/agui/run"),
        (Method::GET, "/api/v2/agents/agt-example/queued-inputs"),
        (Method::POST, "/api/v2/agents/agt-example/responses"),
    ] {
        assert!(!settings_patch(path, &method), "{method} {path}");
        assert!(!needs_owner(path, &method), "{method} {path}");
    }
}

#[tokio::test]
async fn legacy_reopen_route_is_unregistered_without_effects() {
    let (store, instances) = crate::agent_manager::relay::tests::cluster(1).await;
    let instance = &instances[0];
    let id = AgentId("agt-removed-relay-route".into());
    let uri: axum::http::Uri = format!("{PREFIX}/control/{id}/reopen").parse().unwrap();
    let owner = OwnershipToken {
        agent_id: id.clone(),
        instance_id: instance.coordinator.instance_id.clone(),
        epoch: 0,
        protocol: layer2_core::agent_ownership::PROTOCOL_VERSION,
    };
    let method = axum::http::Method::POST;
    let body = b"{}";
    let headers = instance
        .relay
        .authentication
        .signed_headers(
            &owner.instance_id,
            &owner,
            &method,
            &uri,
            axum::http::HeaderMap::new(),
            body,
        )
        .unwrap();
    let response = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .request(method, format!("{}{uri}", instance.address))
        .headers(headers)
        .body(body.as_slice())
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert!(
        layer2_core::agent_ownership::OwnershipStore::owner(store.as_ref(), &id)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(instance.relay.available_slots(capacity::Class::Control), 84);
}
