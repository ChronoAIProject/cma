// formal: core — Read Axum's matched route and attach authority for the resolved subject. | account_access_rules::account_read_route
pub(super) fn account_reader(
    request: &axum::extract::Request,
    resolved: &super::super::RequestAuth,
    verified_proxy: bool,
) -> Option<layer2_core::account_deletion::AccountReadAuthority> {
    use crate::account_access_rules::{
        account_read_route, signed_person_reads_quota, AccountReadRoute,
    };
    use layer2_core::{account_deletion::AccountReadAuthority, Capability};
    let path = request
        .extensions()
        .get::<axum::extract::MatchedPath>()?
        .as_str();
    if signed_person_reads_quota(
        verified_proxy,
        resolved.asserted_person,
        resolved.binding.is_some(),
        request.method().as_str(),
        path,
    ) {
        return Some(AccountReadAuthority::verified(resolved.subject.clone()));
    }
    let key = resolved.account_key();
    let route = account_read_route(
        request.method().as_str(),
        path,
        verified_proxy,
        key.is_some(),
        resolved.authorization.allows(Capability::UseOwnSandboxes),
    );
    let (id, _) = key?;
    match route {
        AccountReadRoute::Refuse => return None,
        AccountReadRoute::Session => {}
        AccountReadRoute::Audit => {
            tracing::info!(actor = "agent_key", route = path, key_id_sha256 = %super::super::identity::key_digest(id), "Personal account read requested");
        }
    }
    Some(AccountReadAuthority::verified(resolved.subject.clone()))
}

pub(super) fn bypasses_ambient_auth(path: &str) -> bool {
    // Recovery routes validate their own authority without requiring an old login.
    if matches!(
        path,
        "/auth/signup-options"
            | "/auth/login"
            | "/auth/callback"
            | super::super::service_authorization::CALLBACK_PATH
            | "/auth/logout"
            | "/.well-known/agent-card.json"
    ) {
        return true;
    }
    let Some(path) = path.strip_prefix('/') else {
        return false;
    };
    let entry = path.split('/').collect::<Vec<_>>();
    matches!(
        entry.as_slice(),
        ["api", "v1", "triggers", "public", public_id]
            | ["api", "v1", "triggers", "public", public_id, "badge.svg"]
            | ["api", "v1", "triggers", "public", public_id, "entry-intent"]
            if !public_id.is_empty()
    ) || matches!(
        entry.as_slice(),
        ["api", "v1", "triggers", "public", public_id, "open", placement_id]
            if !public_id.is_empty() && !placement_id.is_empty()
    )
}

// formal: core — Classify the exact request path before applying the proved rule to each decoded query parameter. | standing_rules::personal_inventory_route
pub(super) fn is_personal_inventory(request: &axum::extract::Request) -> bool {
    use crate::standing_rules::{personal_inventory_query_allows, personal_inventory_route};

    let Some(route) = personal_inventory_route(request.method().as_str(), request.uri().path())
    else {
        return false;
    };
    request.uri().query().is_none_or(|query| {
        url::form_urlencoded::parse(query.as_bytes())
            .all(|(key, value)| personal_inventory_query_allows(route, &key, &value))
    })
}

#[test]
fn personal_inventory_uses_decoded_query_pairs_without_dropping_duplicates() {
    let personal = |method: &str, path: &str| {
        let request = axum::extract::Request::builder()
            .method(method)
            .uri(path)
            .body(axum::body::Body::empty())
            .unwrap();
        is_personal_inventory(&request)
    };

    assert!(personal("GET", "/api/v1/sandboxes?sh%61red=f%61lse"));
    assert!(!personal(
        "GET",
        "/api/v1/sandboxes?shared=false&sh%61red=true"
    ));
    assert!(!personal("GET", "/api/v1/agents?org%61nization="));
    assert!(personal("GET", "/api/v1/agents?shared=true"));
    assert!(!personal("HEAD", "/api/v1/agents"));
}

pub(super) fn capture_relay(request: &axum::extract::Request) -> bool {
    request
        .extensions()
        .get::<axum::extract::MatchedPath>()
        .is_some_and(|path| match (request.method().as_str(), path.as_str()) {
            ("GET", "/api/v1/agents/{id}/models") | ("PATCH", "/api/v1/agents/{id}/settings") => {
                true
            }
            ("GET", "/api/v1/agents/{id}/files/content") => request
                .extensions()
                .get::<super::super::relay::ReuseFilePreviewIdentity>()
                .is_some(),
            _ => false,
        })
}

pub(super) fn approval_target(request: &axum::extract::Request) -> Option<(&str, &str)> {
    if request.method() != axum::http::Method::POST
        || !request
            .headers()
            .contains_key(super::super::nyxid_proxy::HEADER)
    {
        return None;
    }
    let (agent, rest) = request
        .uri()
        .path()
        .strip_prefix("/api/v1/agents/")?
        .split_once("/access-requests/")?;
    let id = rest.strip_suffix("/approve")?;
    [agent, id]
        .iter()
        .all(|part| !part.is_empty() && part.len() <= 256 && !part.contains('/'))
        .then_some((agent, id))
}

#[test]
fn proxy_approval_target_is_only_the_approval_post() {
    let target = |method: &str, path: &str| {
        let request = axum::extract::Request::builder()
            .method(method)
            .uri(path)
            .header(super::super::nyxid_proxy::HEADER, "fixture")
            .body(axum::body::Body::empty())
            .unwrap();
        approval_target(&request).map(|(a, r)| (a.to_owned(), r.to_owned()))
    };
    let path = "/api/v1/agents/agent/access-requests/request/approve";
    assert_eq!(
        target("POST", path),
        Some(("agent".into(), "request".into()))
    );
    assert!(target("POST", "/api/v1/agents/agent/access-requests/request/deny").is_none());
    assert!(target("PUT", "/api/v1/agents/agent/service-access").is_none());
    assert!(target("PUT", path).is_none());
}

/// Attribute a successful subscription command while its verified caller is in scope.
// formal: core — Consume the successful response marker under the scoped caller and emit the audit event. | account_access_rules::subscription_audit
pub(super) async fn audit_subscription(
    signed: bool,
    run: impl std::future::Future<Output = axum::response::Response>,
) -> axum::response::Response {
    use layer2_core::sandbox::{agent_io::ApprovalOrigin, SubscriptionDecision};
    let mut response = run.await;
    if !response.status().is_success() {
        return response;
    }
    let Some(action) = response.extensions_mut().remove::<SubscriptionDecision>() else {
        return response;
    };
    let origin = ApprovalOrigin::current();
    let agent_key = match &origin {
        Some(ApprovalOrigin::AgentKey { id, .. }) => id.as_deref(),
        _ => None,
    };
    let Some((approver, key)) = crate::account_access_rules::subscription_audit(
        matches!(origin, Some(ApprovalOrigin::Person)),
        signed,
        agent_key,
    ) else {
        return response;
    };
    let key_id_sha256 = key.map(super::super::identity::key_digest);
    tracing::info!(parent: None, event = "subscription_sign_in_decision", ?action,
        approver, key_id_sha256, "Subscription request accepted");
    response
}
