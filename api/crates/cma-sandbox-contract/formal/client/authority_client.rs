use cma_sandbox_contract::owner_protocol::{OwnershipFailure, OwnershipPhase, OwnershipFailureReason};

use vstd::prelude::*;

verus! {

pub fn check_ownership_phase_label(value: OwnershipPhase) {
    let actual = value.as_str();
    match value {
        OwnershipPhase::Challenge => assert(actual@ == "challenge"@),
        OwnershipPhase::Confirm => {
            assert(actual@ == "confirm"@); // checks ownership_phase_label with authority_client::check_ownership_phase_label in boundary::authority::ownership_phase_label
        },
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
        OwnershipFailureReason::HttpAuthRefused => {
            assert(actual@ == "http_auth_refused"@); // checks ownership_reason_label with authority_client::check_ownership_reason_label in boundary::authority::ownership_reason_label
        },
        OwnershipFailureReason::HttpRefused => assert(actual@ == "http_refused"@),
        OwnershipFailureReason::MalformedReply => assert(actual@ == "malformed_reply"@),
        OwnershipFailureReason::LocalCapacityRefused => assert(actual@ == "local_capacity_refused"@),
        OwnershipFailureReason::TransportUnavailable => assert(actual@ == "transport_unavailable"@),
        OwnershipFailureReason::Deadline => assert(actual@ == "deadline"@),
        OwnershipFailureReason::AuthorityLost => assert(actual@ == "authority_lost"@),
    }
}

pub fn check_ownership_failure_record(phase: OwnershipPhase, reason: OwnershipFailureReason) {
    let initial = OwnershipFailure::new(phase, reason);
    assert(initial.protocol == None); // checks ownership_failure_record with authority_client::check_ownership_failure_record in boundary::authority::ownership_snapshots_keep_the_observed_protocol_and_lease
    assert(initial.lease_ms == None && initial.http_status == None);
    assert(initial.phase == phase && initial.reason == reason);
}

pub fn check_ownership_status_record(prior: OwnershipFailure, status: u16) {
    let updated = prior.with_status(status);
    assert(updated.lease_ms == prior.lease_ms); // checks ownership_status_record with authority_client::check_ownership_status_record in boundary::authority::ownership_snapshots_keep_the_observed_protocol_and_lease
    assert(updated.protocol == prior.protocol);
    assert(updated.http_status == Some(status));
    assert(updated.phase == prior.phase && updated.reason == prior.reason);
}

pub fn check_ownership_http(phase: OwnershipPhase, status: u16) {
    let failure = OwnershipFailure::http(phase, status);
    assert(failure.phase == phase);
    assert(failure.http_status == Some(status));
    assert(failure.protocol == None && failure.lease_ms == None);
    if status == 404 {
        assert(failure.reason is MissingRoute);
    } else if status == 403 || status == 401 {
        assert(failure.reason is HttpAuthRefused); // checks ownership_http with authority_client::check_ownership_http in boundary::authority::ownership_http
    } else {
        assert(failure.reason is HttpRefused);
    }
}

}
