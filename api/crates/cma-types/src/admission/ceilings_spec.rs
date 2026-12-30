verus! {
// The admission refusal identifies the unavailable capacity in CoreError::code.
pub open spec fn capacity_code(kind: CapacityKind, label: &str) -> bool {
    &&& (kind is Registrations) == (label@ == "registration_closed"@)
    &&& (kind is RetainedHomes) == (label@ == "sandbox_capacity_unavailable"@)
    &&& (kind is ActiveSessions) == (label@ == "session_capacity_unavailable"@)
}

// The public guidance distinguishes closed sign-ups from retryable capacity refusals.
pub open spec fn capacity_guidance(kind: CapacityKind, label: &str) -> bool {
    &&& (kind is Registrations) == (label@ == "New sign-ups are temporarily closed. Existing accounts are unaffected."@)
    &&& (kind is RetainedHomes) == (label@ == "Sandbox capacity is temporarily unavailable. Retry later."@)
    &&& (kind is ActiveSessions) == (label@ == "Active session capacity is temporarily unavailable. Retry later."@)
}
}
