verus! {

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

pub open spec fn key_evidence_rule(
    claims: &KeyClaims,
    now: u64,
    permissions: Option<Vec<String>>,
    result: Result<KeyEvidence, EvidenceRefusal>,
) -> bool {
    let issued = claims.issued_at.is_some() && 1 <= claims.issued_at->Some_0 <= now;
    let live = claims.expires_at.is_none() || (claims.expires_at->Some_0.is_some()
        && now < claims.expires_at->Some_0->Some_0);
    let authentic = claims.active == Some(true) && claims.identity_matches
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
