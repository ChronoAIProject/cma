use cma_service_auth::{auth_refusal, bearer_admin, bearer_grants, check_bounded_text, is_service_key, service_key_admin, service_key_grants, service_key_id, service_key_subject, validate_introspection, validate_key_claims, AuthError, EvidenceRefusal, Introspection, KeyClaims, KeyIdentity, Principal, Service, ServiceKeyPrincipal};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn bearer_requires_exact_membership(principal: &Principal, permission: &str) {
    let actual = principal.require(permission);
    let ghost grants = bearer_grants(principal)@;
    let ghost accepted = exists |i: int| 0 <= i < grants.len()
        && ((#[trigger] grants[i])@ == permission@ || grants[i]@ == bearer_admin(principal));
    let ghost expected = if accepted { Ok(()) } else { Err(AuthError::Forbidden) };
    assert(actual == expected); // checks bearer_requirement as bearer-require with principals::bearer_requires_exact_membership in authority::both_principals_require_an_exact_permission_or_the_configured_admin_grant
}

pub fn service_key_requires_exact_membership(principal: &ServiceKeyPrincipal, permission: &str) {
    let actual = principal.require(permission);
    let ghost grants = service_key_grants(principal)@;
    let ghost accepted = exists |i: int| 0 <= i < grants.len()
        && ((#[trigger] grants[i])@ == permission@ || grants[i]@ == service_key_admin(principal));
    let ghost expected = if accepted { Ok(()) } else { Err(AuthError::Forbidden) };
    assert(actual == expected); // checks service_key_requirement as service-key-require with principals::service_key_requires_exact_membership in authority::both_principals_require_an_exact_permission_or_the_configured_admin_grant
}

pub fn key_prefix_uses_utf8_bytes(token: &str) {
    let result = is_service_key(token);
    let ghost bytes = token.spec_bytes();
    let ghost expected = (bytes.len() >= 4 && bytes.subrange(0, 4) =~= seq![b'n', b'y', b'x', b'_'])
        || (bytes.len() >= 9 && bytes.subrange(0, 9)
            =~= seq![b'n', b'y', b'x', b'i', b'd', b'_', b'a', b'g', b'_']);
    assert(result == expected); // checks service_key_token_classification as key-prefix-wrapper with principals::key_prefix_uses_utf8_bytes in service_key_prefix_preserves_exact_initial_ascii_bytes
}

pub fn bearer_introspection_binds_resource() {
    proof {
        reveal_strlit("owner");
        reveal_strlit("service-a");
        reveal_strlit("service-b");
    }
    let mut resource = Vec::new();
    resource.push("service-b".to_owned());
    let result = validate_introspection("issuer", "service-a", Service::EventGateway, Introspection {
        active: true, sub: Some("owner".to_owned()), iss: Some("issuer".to_owned()),
        exp: Some(11), token_type: Some("access".to_owned()), resource: Some(resource),
        permissions: Some(Vec::new()),
    }, 10);
    assert(result == Err(AuthError::Unauthenticated)); // checks bearer_introspection_rule as bearer-introspection with principals::bearer_introspection_binds_resource in authority::introspection_refusal_order_and_expiry_boundaries
}

pub fn introspected_key_keeps_subject_and_key_id_distinct(subject: &str, key_id: &str)
    requires cma_service_auth::bounded_text_rule(subject@, 512, true),
        cma_service_auth::bounded_text_rule(key_id@, 512, true),
{
    let claims = KeyClaims {
        active: Some(true),
        identity: KeyIdentity { issuer: Some("issuer"), audience: Some("audience"),
            token_type: Some("api_key"), proxy_scope: true, has_resource: false },
        subject: Some(subject), key_id: Some(key_id), issued_at: Some(1), expires_at: None,
    };
    let result = validate_key_claims("issuer", "audience", Service::EventGateway, claims, 1, Some(Vec::new()));
    assert(result is Ok && service_key_subject(&result->Ok_0) == subject@ && service_key_id(&result->Ok_0) == key_id@ && service_key_admin(&result->Ok_0) == "cma-eg:admin"@); // checks service_key_principal_rule as key-principal with principals::introspected_key_keeps_subject_and_key_id_distinct in authority::introspection_refusal_order_and_expiry_boundaries
}

pub fn evidence_refusals_keep_their_public_kind() {
    let invalid = auth_refusal(EvidenceRefusal::Unauthenticated);
    let unavailable = auth_refusal(EvidenceRefusal::Unavailable);
    assert(invalid == AuthError::Unauthenticated && unavailable == AuthError::Unavailable); // checks auth_refusal_rule as auth-refusal with principals::evidence_refusals_keep_their_public_kind in authority::introspection_refusal_order_and_expiry_boundaries
}

pub fn bounded_text_rejects_control_and_blank(input: &str, max: usize) {
    let checked = check_bounded_text(input, max);
    let ghost text = input@;
    let ghost blank = forall |i: int| 0 <= i < text.len() ==> (#[trigger] text[i]).is_whitespace();
    let ghost clean = forall |i: int| 0 <= i < text.len() ==> {
        let code = (#[trigger] text[i]) as u32;
        32 <= code && (code < 127 || code >= 160)
    };
    assert(checked == (input.spec_bytes().len() <= max && !blank && clean)); // checks bounded_text_rule as bounded-text with principals::bounded_text_rejects_control_and_blank in authority::introspection_refusal_order_and_expiry_boundaries
}

pub fn logout_origin_must_be_unique_and_exact() {
    let allowed = cma_service_auth::check_origin(1, Some("https://one.example"), "https://one.example");
    let repeated = cma_service_auth::check_origin(2, Some("https://one.example"), "https://one.example");
    assert(allowed == Ok(()) && repeated == Err(AuthError::Forbidden)); // checks origin_rule as browser-origin with principals::logout_origin_must_be_unique_and_exact in authority::browser_logout_requires_one_exact_origin_and_one_cookie
}

pub fn repeated_browser_cookies_are_refused() {
    let cookies: &[&str] = &["short", "short"];
    let repeated = cma_service_auth::select_cookie(cookies);
    assert(repeated == Err(AuthError::Unauthenticated)); // checks cookie_selection_rule as browser-cookie-selection with principals::repeated_browser_cookies_are_refused in authority::browser_logout_requires_one_exact_origin_and_one_cookie
}

pub fn browser_cookie_has_exact_wire_spelling(cookie: &str) {
    let valid = cma_service_auth::valid_cookie_handle(cookie);
    let ghost bytes = cookie.spec_bytes();
    let ghost exact = bytes.len() == 43 && forall |i: int| 0 <= i < bytes.len() ==> {
        let ch = #[trigger] bytes[i];
        (b'0' <= ch <= b'9') || (b'a' <= ch <= b'z') || (b'A' <= ch <= b'Z') || ch == b'_' || ch == b'-'
    };
    assert(valid == exact); // checks cookie_handle_rule as browser-cookie-handle with principals::browser_cookie_has_exact_wire_spelling in authority::browser_logout_requires_one_exact_origin_and_one_cookie
}

}
