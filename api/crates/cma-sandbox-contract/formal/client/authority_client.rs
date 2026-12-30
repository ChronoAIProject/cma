use cma_sandbox_contract::owner_protocol::{OwnershipFailure, OwnershipPhase, OwnershipFailureReason};

verus! {

pub fn check_ownership_phase_label(value: OwnershipPhase) {
    let actual = value.as_str();
    match value {
        OwnershipPhase::Challenge => assert(actual@ == "challenge"@),
        OwnershipPhase::Confirm => assert(actual@ == "confirm"@),
        OwnershipPhase::Renew => assert(actual@ == "renew"@),
        OwnershipPhase::Revoke => assert(actual@ == "revoke"@),
    }
}

pub fn check_ownership_reason_label(value: OwnershipFailureReason) {
    let actual = value.as_str();
    match value {
        OwnershipFailureReason::MissingRoute => assert(actual@ == "missing_route"@),
        OwnershipFailureReason::ProtocolMismatch => assert(actual@ == "protocol_mismatch"@),
        OwnershipFailureReason::LeaseMismatch => assert(actual@ == "lease_mismatch"@),
        OwnershipFailureReason::HttpAuthRefused => assert(actual@ == "http_auth_refused"@),
        OwnershipFailureReason::HttpRefused => assert(actual@ == "http_refused"@),
        OwnershipFailureReason::MalformedReply => assert(actual@ == "malformed_reply"@),
        OwnershipFailureReason::LocalCapacityRefused => assert(actual@ == "local_capacity_refused"@),
        OwnershipFailureReason::TransportUnavailable => assert(actual@ == "transport_unavailable"@),
        OwnershipFailureReason::Deadline => assert(actual@ == "deadline"@),
        OwnershipFailureReason::AuthorityLost => assert(actual@ == "authority_lost"@),
    }
}

pub fn check_ownership_http(phase: OwnershipPhase, status: u16) {
    let failure = OwnershipFailure::http(phase, status);
    assert(failure.phase == phase);
    assert(failure.http_status == Some(status));
    assert(failure.protocol == None && failure.lease_ms == None);
    if status == 404 {
        assert(failure.reason is MissingRoute);
    } else if status == 403 || status == 401 {
        assert(failure.reason is HttpAuthRefused);
    } else {
        assert(failure.reason is HttpRefused);
    }
}

}
