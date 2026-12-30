use cma_sandbox_contract::owner_protocol::{OwnershipFailure, OwnershipPhase, OwnershipFailureReason};

#[test]
fn ownership_phase_label() {
    assert_eq!(OwnershipPhase::Challenge.as_str(), "challenge");
    assert_eq!(OwnershipPhase::Confirm.as_str(), "confirm");
    assert_eq!(OwnershipPhase::Renew.as_str(), "renew");
    assert_eq!(OwnershipPhase::Revoke.as_str(), "revoke");
}

#[test]
fn ownership_reason_label() {
    assert_eq!(OwnershipFailureReason::MissingRoute.as_str(), "missing_route");
    assert_eq!(OwnershipFailureReason::ProtocolMismatch.as_str(), "protocol_mismatch");
    assert_eq!(OwnershipFailureReason::LeaseMismatch.as_str(), "lease_mismatch");
    assert_eq!(OwnershipFailureReason::HttpAuthRefused.as_str(), "http_auth_refused");
    assert_eq!(OwnershipFailureReason::HttpRefused.as_str(), "http_refused");
    assert_eq!(OwnershipFailureReason::MalformedReply.as_str(), "malformed_reply");
    assert_eq!(OwnershipFailureReason::LocalCapacityRefused.as_str(), "local_capacity_refused");
    assert_eq!(OwnershipFailureReason::TransportUnavailable.as_str(), "transport_unavailable");
    assert_eq!(OwnershipFailureReason::Deadline.as_str(), "deadline");
    assert_eq!(OwnershipFailureReason::AuthorityLost.as_str(), "authority_lost");
}

#[test]
fn ownership_http() {
    use OwnershipFailureReason::*;
    for status in 0..=u16::MAX {
        let failure = OwnershipFailure::http(OwnershipPhase::Renew, status);
        let expected = match status {
            401 | 403 => HttpAuthRefused,
            404 => MissingRoute,
            _ => HttpRefused,
        };
        assert_eq!(failure.phase, OwnershipPhase::Renew);
        assert_eq!(failure.reason, expected);
        assert_eq!(failure.http_status, Some(status));
        assert_eq!(failure.protocol, None);
        assert_eq!(failure.lease_ms, None);
    }
}

#[test]
fn default_port_exposes_the_closed_revoke_fault_kind() {
    use cma_sandbox_contract::owner_protocol::RevokeQualificationFault;
    assert_ne!(RevokeQualificationFault::Stale, RevokeQualificationFault::Invalid);
}
