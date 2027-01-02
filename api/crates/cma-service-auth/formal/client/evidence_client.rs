use cma_service_auth::{
    check_access_evidence, check_key_evidence, is_proxy_scope, matches_key_identity, EvidenceRefusal,
    KeyClaims, KeyIdentity,
};
use vstd::prelude::*;

verus! {

pub fn check_access_expiry() {
    let expired = check_access_evidence(true, true, true, true, Some(10), 10, Some("subject".to_owned()), None);
    assert(expired == Err(EvidenceRefusal::Unauthenticated)); // checks access_evidence_rule as access-evidence with evidence::check_access_expiry in authority::introspection_refusal_order_and_expiry_boundaries
    let unavailable = check_access_evidence(true, true, true, true, Some(11), 10, Some("subject".to_owned()), None);
    assert(unavailable == Err(EvidenceRefusal::Unavailable));
    let accepted = check_access_evidence(true, true, true, true, Some(11), 10, Some("subject".to_owned()), Some(Vec::new()));
    assert(accepted is Ok);
    assert(accepted->Ok_0.2 == 11);
}

pub fn check_key_expiry() {
    let malformed = check_key_evidence(KeyClaims {
        active: Some(true), identity: fixture_key_identity(), subject: Some("subject"), key_id: Some("id"),
        issued_at: Some(10), expires_at: Some(None),
    }, "issuer", "service", 10, None);
    assert(malformed == Err(EvidenceRefusal::Unauthenticated)); // checks key_evidence_rule as key-evidence with evidence::check_key_expiry in authority::introspection_refusal_order_and_expiry_boundaries
    let accepted = check_key_evidence(KeyClaims {
        active: Some(true), identity: fixture_key_identity(), subject: Some("subject"), key_id: Some("id"),
        issued_at: Some(10), expires_at: None,
    }, "issuer", "service", 10, Some(Vec::new()));
    assert(accepted is Ok);
    assert(accepted->Ok_0.2 == 10 && accepted->Ok_0.3 is None);
    let missing_activity = check_key_evidence(KeyClaims {
        active: None, identity: fixture_key_identity(), subject: None, key_id: None,
        issued_at: None, expires_at: None,
    }, "issuer", "service", 10, None);
    assert(missing_activity == Err(EvidenceRefusal::Unavailable));
    let wrong_audience = check_key_evidence(KeyClaims {
        active: Some(true), identity: fixture_key_identity(), subject: Some("subject"), key_id: Some("id"),
        issued_at: Some(10), expires_at: None,
    }, "issuer", "another-service", 10, None);
    assert(wrong_audience == Err(EvidenceRefusal::Unauthenticated));
}

fn fixture_key_identity() -> (identity: KeyIdentity<'static>)
    ensures
        identity.issuer == Some("issuer"),
        identity.audience == Some("service"),
        identity.token_type == Some("api_key"),
        identity.proxy_scope && !identity.has_resource,
{
    KeyIdentity {
        issuer: Some("issuer"), audience: Some("service"), token_type: Some("api_key"),
        proxy_scope: true, has_resource: false,
    }
}

pub fn check_key_identity() {
    let identity = fixture_key_identity();
    let valid = matches_key_identity(&identity, "issuer", "service");
    let other_issuer = matches_key_identity(&identity, "service", "service");
    let other_audience = matches_key_identity(&identity, "issuer", "issuer");
    assert(valid && !other_issuer && !other_audience); // checks key_identity_matches as key-identity with evidence::check_key_identity in authority::introspection_refusal_order_and_expiry_boundaries
}

pub fn check_proxy_scope() {
    let exact = is_proxy_scope("proxy");
    let prefixed = is_proxy_scope("proxy:read");
    let uppercase = is_proxy_scope("Proxy");
    assert(exact && !prefixed && !uppercase); // checks proxy_scope_word as proxy-scope with evidence::check_proxy_scope in authority::introspection_refusal_order_and_expiry_boundaries
}

pub fn check_proxy_scope_list() {
    use cma_service_auth::proxy_scope_present;
    let empty = proxy_scope_present(&[]);
    let single = proxy_scope_present(&["proxy"]);
    let tail = proxy_scope_present(&["read", "Proxy", "proxy"]);
    let head = proxy_scope_present(&["proxy", "Proxy", "proxy:read"]);
    let bad = proxy_scope_present(&["read", "Proxy", "proxy:read"]);
    assert(!empty && single && tail && head && !bad); // checks proxy_scope_membership with evidence::check_proxy_scope_list in authority::introspection_refusal_order_and_expiry_boundaries
}

}
