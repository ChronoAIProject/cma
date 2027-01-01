verus! {

pub open spec fn ownership_phase_label(value: OwnershipPhase, label: &str) -> bool {
    &&& (value is Challenge) == (label@ == "challenge"@)
    &&& (value is Confirm) == (label@ == "confirm"@)
    &&& (value is Renew) == (label@ == "renew"@)
    &&& (value is Revoke) == (label@ == "revoke"@)
}

pub open spec fn ownership_reason_label(value: OwnershipFailureReason, label: &str) -> bool {
    &&& (value is MissingRoute) == (label@ == "missing_route"@)
    &&& (value is ProtocolMismatch) == (label@ == "protocol_mismatch"@)
    &&& (value is LeaseMismatch) == (label@ == "lease_mismatch"@)
    &&& (value is HttpAuthRefused) == (label@ == "http_auth_refused"@)
    &&& (value is HttpRefused) == (label@ == "http_refused"@)
    &&& (value is MalformedReply) == (label@ == "malformed_reply"@)
    &&& (value is LocalCapacityRefused) == (label@ == "local_capacity_refused"@)
    &&& (value is TransportUnavailable) == (label@ == "transport_unavailable"@)
    &&& (value is Deadline) == (label@ == "deadline"@)
    &&& (value is AuthorityLost) == (label@ == "authority_lost"@)
}

pub open spec fn ownership_failure_record(
    phase: OwnershipPhase,
    reason: OwnershipFailureReason,
    result: OwnershipFailure,
) -> bool {
    &&& result.phase == phase
    &&& result.reason == reason
    &&& result.http_status == None
    &&& result.protocol == None
    &&& result.lease_ms == None
}

pub open spec fn ownership_status_record(
    prior: OwnershipFailure,
    status: u16,
    result: OwnershipFailure,
) -> bool {
    &&& result.phase == prior.phase
    &&& result.reason == prior.reason
    &&& result.http_status == Some(status)
    &&& result.protocol == prior.protocol
    &&& result.lease_ms == prior.lease_ms
}

pub open spec fn ownership_http(phase: OwnershipPhase, status: u16, result: OwnershipFailure) -> bool {
    &&& result.phase == phase
    &&& result.http_status == Some(status)
    &&& result.protocol == None
    &&& result.lease_ms == None
    &&& (result.reason is MissingRoute) == (status == 404)
    &&& (result.reason is HttpAuthRefused) == (status == 401 || status == 403)
    &&& (result.reason is HttpRefused) == (status != 401 && status != 403 && status != 404)
}

pub open spec fn ownership_settlement_class_rule(
    observation: OwnershipFailure, origin: Option<ReceiverSettlementFailure>,
    result: ReceiverSettlementFailure,
) -> bool {
    &&& (origin matches Some(retained) ==> result == retained)
    &&& (origin is None ==> match result {
        ReceiverSettlementFailure::Deadline => observation.reason is Deadline,
        ReceiverSettlementFailure::Unavailable => observation.reason is LocalCapacityRefused,
        ReceiverSettlementFailure::IncompatibleProtocol =>
            observation.reason is ProtocolMismatch || observation.reason is LeaseMismatch,
        ReceiverSettlementFailure::Invalid => observation.reason is MalformedReply
            || observation.reason is HttpAuthRefused || observation.reason is HttpRefused
            || observation.reason is MissingRoute,
        ReceiverSettlementFailure::AuthorityLost => observation.reason is AuthorityLost,
        ReceiverSettlementFailure::Unclassified => observation.reason is TransportUnavailable,
    })
}

}
