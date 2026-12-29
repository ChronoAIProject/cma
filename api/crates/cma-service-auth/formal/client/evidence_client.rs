use cma_service_auth::{
    check_access_evidence, check_key_evidence, EvidenceRefusal, KeyClaims,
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
        active: Some(true), identity_matches: true, subject: Some("subject"), key_id: Some("id"),
        issued_at: Some(10), expires_at: Some(None),
    }, 10, None);
    assert(malformed == Err(EvidenceRefusal::Unauthenticated)); // checks key_evidence_rule as key-evidence with evidence::check_key_expiry in authority::introspection_refusal_order_and_expiry_boundaries
    let accepted = check_key_evidence(KeyClaims {
        active: Some(true), identity_matches: true, subject: Some("subject"), key_id: Some("id"),
        issued_at: Some(10), expires_at: None,
    }, 10, Some(Vec::new()));
    assert(accepted is Ok);
    assert(accepted->Ok_0.2 == 10 && accepted->Ok_0.3 is None);
    let missing_activity = check_key_evidence(KeyClaims {
        active: None, identity_matches: false, subject: None, key_id: None,
        issued_at: None, expires_at: None,
    }, 10, None);
    assert(missing_activity == Err(EvidenceRefusal::Unavailable));
}

}
