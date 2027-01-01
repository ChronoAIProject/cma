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

pub(super) fn is_personal_inventory(request: &axum::extract::Request) -> bool {
    let path = request.uri().path();
    request.method() == axum::http::Method::GET
        && matches!(path, "/api/v1/agents" | "/api/v1/sandboxes")
        && !request.uri().query().is_some_and(|query| {
            url::form_urlencoded::parse(query.as_bytes()).any(|(key, value)| {
                key == "organization"
                    || (path == "/api/v1/sandboxes" && key == "shared" && value != "false")
            })
        })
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

// formal: core — Pass the actual credential source and verified subject into the plan, then check browser custody before issuing write evidence. | auth::notification_credential::notification_credential_plan
pub(super) async fn notification_credential(
    auth: &super::super::AuthState,
    origin_allowed: bool,
    operation: super::super::notification_credential::NotificationRequest,
    resolved: &super::super::RequestAuth,
    context: &layer2_core::resource_access::CallerContext,
    verified_proxy: bool,
    owner_session: Option<&layer2_core::account_deletion::OwnerSessionAuthority>,
    browser_proof: Option<&super::super::relay::BrowserRelayProof>,
) -> Result<
    Option<super::super::notification_credential::NotificationOwnerCredential>,
    axum::http::StatusCode,
> {
    use super::super::notification_credential::{
        notification_credential_plan, NotificationCredentialClass, NotificationCredentialPlan,
        NotificationOwnerCredential,
    };

    let browser = owner_session.zip(browser_proof).map(|(owner, proof)| {
        (
            owner.subject().as_str(),
            proof.verified_subject().as_str(),
            proof,
        )
    });
    let plan = notification_credential_plan(
        operation,
        resolved.subject.as_str(),
        &resolved.credential_source,
        resolved.binding.is_some(),
        verified_proxy,
        resolved.account_key().map(|(id, _)| id),
        browser,
        origin_allowed,
    );
    let class = match plan {
        NotificationCredentialPlan::Refuse => return Ok(None),
        NotificationCredentialPlan::Attach(class) => class,
        NotificationCredentialPlan::RecheckBrowser(proof) => {
            proof.current_session(auth, context).await?;
            NotificationCredentialClass::Browser
        }
    };
    Ok(Some(NotificationOwnerCredential::new(
        resolved.subject.clone(),
        class,
    )))
}
