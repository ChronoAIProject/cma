use crate::bounded_text::bounded_text_eligible;
use crate::evidence::{key_identity_matches, KeyEvidence};
use crate::permissions::permission_requirement;
use vstd::string::StringSliceAdditionalSpecFns;
verus! {

pub closed spec fn service_key_admin(principal: &ServiceKeyPrincipal) -> Seq<char> {
    principal.admin_permission@
}

pub closed spec fn service_key_grants(principal: &ServiceKeyPrincipal) -> Vec<String> {
    principal.permissions
}

pub closed spec fn service_key_subject(principal: &ServiceKeyPrincipal) -> Seq<char> {
    principal.subject@
}

pub closed spec fn service_key_id(principal: &ServiceKeyPrincipal) -> Seq<char> {
    principal.key_id@
}

pub closed spec fn service_key_times(principal: &ServiceKeyPrincipal) -> (u64, Option<u64>) {
    (principal.issued_at, principal.expires_at)
}

pub open spec fn service_key_requirement(
    principal: &ServiceKeyPrincipal,
    permission: &str,
    result: Result<(), AuthError>,
) -> bool {
    permission_requirement(service_key_grants(principal)@, permission@, service_key_admin(principal), result)
}

pub open spec fn service_key_token_classification(token: &str, result: bool) -> bool {
    prefix::service_key_prefix(token.spec_bytes(), result)
}

pub open spec fn service_key_carries(
    service: Service,
    principal: &ServiceKeyPrincipal,
    evidence: KeyEvidence<'_>,
) -> bool {
    &&& service_key_subject(principal) == evidence.0@
    &&& service_key_id(principal) == evidence.1@
    &&& service_key_times(principal) == (evidence.2, evidence.3)
    &&& service_key_grants(principal) == evidence.4
    &&& service is EventGateway && service_key_admin(principal) == "cma-eg:admin"@
}

pub open spec fn service_key_principal_rule(
    issuer: &str,
    audience: &str,
    service: Service,
    claims: &KeyClaims<'_>,
    now: u64,
    permissions: Option<Vec<String>>,
    result: Result<ServiceKeyPrincipal, AuthError>,
) -> bool {
    let subject_ok = claims.subject.is_some() && bounded_text_eligible(claims.subject->Some_0@, 512);
    let id_ok = claims.key_id.is_some() && bounded_text_eligible(claims.key_id->Some_0@, 512);
    let time_ok = claims.issued_at.is_some() && 1 <= claims.issued_at->Some_0 <= now
        && (claims.expires_at.is_none() || (claims.expires_at->Some_0.is_some()
            && now < claims.expires_at->Some_0->Some_0));
    let authenticated = claims.active == Some(true) && key_identity_matches(&claims.identity, issuer, audience)
        && subject_ok && id_ok && time_ok;
    match result {
        Err(AuthError::Unauthenticated) => claims.active.is_some() && !authenticated,
        Err(AuthError::Unavailable) => claims.active.is_none() || (authenticated && permissions.is_none()),
        Ok(principal) => authenticated && permissions.is_some() && service_key_carries(service, &principal, (
            claims.subject->Some_0,
            claims.key_id->Some_0,
            claims.issued_at->Some_0,
            if claims.expires_at.is_some() { claims.expires_at->Some_0 } else { None },
            permissions->Some_0,
        )),
        _ => false,
    }
}

}
