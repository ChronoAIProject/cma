use cma_sandbox_domain::access_audit::{
    valid_header, valid_interval, valid_observation, valid_observations, valid_share, Basis,
    Header, Observation, Share,
};

verus! {

pub fn check_audit_header() {
    let last = valid_header(Header {
        sandbox_present: true,
        created: Some(500),
        captured: Some(0),
        revision: i64::MAX as u64,
        observations: 130,
    }, 128);
    assert(last); // checks audit_header with check_audit_header in authorization_audit_fields_and_refusals
    let over = valid_header(Header {
        sandbox_present: true,
        created: Some(500),
        captured: Some(0),
        revision: 0,
        observations: 131,
    }, 128);
    assert(!over);
}

pub fn check_audit_share() {
    let last = valid_share(&Share { id_present: true, revision: 11 }, 11);
    assert(last); // checks audit_share with check_audit_share in authorization_audit_basis_checks_retained_evidence
    let next = valid_share(&Share { id_present: true, revision: 12 }, 11);
    assert(!next);
    let no_revision = valid_share(&Share { id_present: true, revision: 0 }, 11);
    assert(!no_revision);
}

pub fn check_audit_interval() {
    let last = valid_interval(Some(100), Some(160), 60);
    assert(last); // checks audit_interval with check_audit_interval in authorization_audit_basis_checks_retained_evidence
    let next = valid_interval(Some(100), Some(161), 60);
    assert(!next);
    let reversed = valid_interval(Some(100), Some(99), 60);
    assert(!reversed);
}

pub fn check_audit_observation() {
    let missing_subject = valid_observation(&Observation {
        has_capabilities: true,
        grants_requested_capability: true,
        basis: Basis::Recipient { subject_present: false, share: Share { id_present: true, revision: 7 } },
    }, 7, 60);
    assert(!missing_subject); // checks audit_observation with check_audit_observation in authorization_audit_basis_checks_retained_evidence
    let wrong_generation = valid_observation(&Observation {
        has_capabilities: true,
        grants_requested_capability: true,
        basis: Basis::Binding { id_present: true, generation: 0 },
    }, 7, 60);
    assert(!wrong_generation);
}

pub fn check_audit_observations() {
    let no_grant = valid_observations(&[Observation {
        has_capabilities: true,
        grants_requested_capability: false,
        basis: Basis::Independent,
    }], 0, 60);
    assert(!no_grant); // checks audit_observations with check_audit_observations in authorization_audit_fields_and_refusals
    let grant = valid_observations(&[Observation {
        has_capabilities: true,
        grants_requested_capability: true,
        basis: Basis::Independent,
    }], 0, 60);
    assert(grant);
}

}
