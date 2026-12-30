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

pub open spec fn ownership_http(phase: OwnershipPhase, status: u16, result: OwnershipFailure) -> bool {
    &&& result.phase == phase
    &&& result.http_status == Some(status)
    &&& result.protocol == None
    &&& result.lease_ms == None
    &&& (result.reason is MissingRoute) == (status == 404)
    &&& (result.reason is HttpAuthRefused) == (status == 401 || status == 403)
    &&& (result.reason is HttpRefused) == (status != 401 && status != 403 && status != 404)
}

}
