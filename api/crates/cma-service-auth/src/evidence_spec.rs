verus! {
pub open spec fn proxy_scope_membership(scopes: Seq<&str>) -> bool {
    exists |i: int| 0 <= i < scopes.len() && (#[trigger] scopes[i])@ == "proxy"@
}


pub open spec fn access_evidence_rule(
    active: bool,
    issuer: bool,
    token_type: bool,
    resource: bool,
    expires_at: Option<u64>,
    now: u64,
    subject: Option<String>,
    permissions: Option<Vec<String>>,
    result: Result<AccessEvidence, EvidenceRefusal>,
) -> bool {
    let authentic = active && issuer && token_type && resource && subject.is_some()
        && expires_at.is_some() && now < expires_at->Some_0;
    if !authentic {
        result == Err(EvidenceRefusal::Unauthenticated)
    } else if permissions.is_none() {
        result == Err(EvidenceRefusal::Unavailable)
    } else {
        result == Ok((subject->Some_0, permissions->Some_0, expires_at->Some_0))
    }
}

pub open spec fn key_identity_matches(
    identity: &KeyIdentity,
    issuer: &str,
    audience: &str,
) -> bool {
    &&& identity.issuer.is_some() && identity.issuer->Some_0@ == issuer@
    &&& identity.audience.is_some() && identity.audience->Some_0@ == audience@
    &&& identity.token_type.is_some() && identity.token_type->Some_0@ == "api_key"@
    &&& identity.proxy_scope
    &&& !identity.has_resource
}

pub open spec fn proxy_scope_word(scope: &str, result: bool) -> bool {
    result == (scope@ == "proxy"@)
}

pub open spec fn key_evidence_rule(
    claims: &KeyClaims,
    issuer: &str,
    audience: &str,
    now: u64,
    permissions: Option<Vec<String>>,
    result: Result<KeyEvidence, EvidenceRefusal>,
) -> bool {
    let issued = claims.issued_at.is_some() && 1 <= claims.issued_at->Some_0 <= now;
    let live = claims.expires_at.is_none() || (claims.expires_at->Some_0.is_some()
        && now < claims.expires_at->Some_0->Some_0);
    let authentic = claims.active == Some(true) && key_identity_matches(&claims.identity, issuer, audience)
        && claims.subject.is_some() && claims.key_id.is_some() && issued && live;
    if claims.active.is_none() || (authentic && permissions.is_none()) {
        result == Err(EvidenceRefusal::Unavailable)
    } else if authentic {
        let expires = if claims.expires_at.is_some() { claims.expires_at->Some_0 } else { None };
        result == Ok((claims.subject->Some_0, claims.key_id->Some_0, claims.issued_at->Some_0,
            expires, permissions->Some_0))
    } else {
        result == Err(EvidenceRefusal::Unauthenticated)
    }
}

}
