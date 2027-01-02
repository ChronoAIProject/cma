#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("evidence_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum EvidenceRefusal {
    Unauthenticated,
    Unavailable,
}

pub type AccessEvidence = (String, Vec<String>, u64);
pub type KeyEvidence<'a> = (&'a str, &'a str, u64, Option<u64>, Vec<String>);

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct KeyIdentity<'a> {
    pub issuer: Option<&'a str>,
    pub audience: Option<&'a str>,
    pub token_type: Option<&'a str>,
    pub proxy_scope: bool,
    pub has_resource: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct KeyClaims<'a> {
    pub active: Option<bool>,
    pub identity: KeyIdentity<'a>,
    pub subject: Option<&'a str>,
    pub key_id: Option<&'a str>,
    pub issued_at: Option<u64>,
    // Missing, present but malformed, and present with an integer are distinct.
    pub expires_at: Option<Option<u64>>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures proxy_scope_word(scope, result)))]
pub fn is_proxy_scope(scope: &str) -> bool {
    scope == "proxy"
}

// Rule — A proxy grant is present only if the exact proxy token occurs anywhere in the scope.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures found == proxy_scope_membership(scopes@)))]
pub fn proxy_scope_present(scopes: &[&str]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= scopes.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] scopes@[i])@ != "proxy"@,
        decreases scopes.len() - index,
    ))]
    while index < scopes.len() {
        if is_proxy_scope(scopes[index]) {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == key_identity_matches(identity, issuer, audience)))]
pub fn matches_key_identity(identity: &KeyIdentity<'_>, issuer: &str, audience: &str) -> bool {
    let (Some(asserted_issuer), Some(asserted_audience), Some(token_type)) =
        (identity.issuer, identity.audience, identity.token_type)
    else {
        return false;
    };
    asserted_issuer == issuer
        && asserted_audience == audience
        && token_type == "api_key"
        && identity.proxy_scope
        && !identity.has_resource
}

#[allow(clippy::too_many_arguments)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures access_evidence_rule(active, issuer, token_type, resource, expires_at, now, subject, permissions, result)))]
pub fn check_access_evidence(
    active: bool,
    issuer: bool,
    token_type: bool,
    resource: bool,
    expires_at: Option<u64>,
    now: u64,
    subject: Option<String>,
    permissions: Option<Vec<String>>,
) -> Result<AccessEvidence, EvidenceRefusal> {
    if !(active && issuer && token_type && resource) {
        return Err(EvidenceRefusal::Unauthenticated);
    }
    match (subject, expires_at) {
        (Some(subject), Some(exp)) if exp > now => match permissions {
            Some(permissions) => Ok((subject, permissions, exp)),
            None => Err(EvidenceRefusal::Unavailable),
        },
        _ => Err(EvidenceRefusal::Unauthenticated),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures key_evidence_rule(&claims, issuer, audience, now, permissions, result)))]
pub fn check_key_evidence<'a>(
    claims: KeyClaims<'a>,
    issuer: &str,
    audience: &str,
    now: u64,
    permissions: Option<Vec<String>>,
) -> Result<KeyEvidence<'a>, EvidenceRefusal> {
    match claims.active {
        None => return Err(EvidenceRefusal::Unavailable),
        Some(false) => return Err(EvidenceRefusal::Unauthenticated),
        Some(true) => (),
    }
    if !matches_key_identity(&claims.identity, issuer, audience) {
        return Err(EvidenceRefusal::Unauthenticated);
    }
    let (Some(subject), Some(key_id), Some(iat)) =
        (claims.subject, claims.key_id, claims.issued_at)
    else {
        return Err(EvidenceRefusal::Unauthenticated);
    };
    if iat == 0 || iat > now {
        return Err(EvidenceRefusal::Unauthenticated);
    }
    let exp = match claims.expires_at {
        None => None,
        Some(Some(exp)) if exp > now => Some(exp),
        _ => return Err(EvidenceRefusal::Unauthenticated),
    };
    match permissions {
        Some(permissions) => Ok((subject, key_id, iat, exp, permissions)),
        None => Err(EvidenceRefusal::Unavailable),
    }
}
