pub mod binding_index;
pub mod delegated_routes;
pub mod transport;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// A reservation succeeds exactly when it fits in the remaining budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reservation_fits(current, amount, limit, result)))]
pub fn next_reservation(current: usize, amount: usize, limit: usize) -> Option<usize> {
    match current.checked_add(amount) {
        Some(next) if next <= limit => Some(next),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sized_record_bytes(current, written, result)))]
pub fn count_serialized_bytes(current: usize, written: usize) -> usize {
    current.saturating_add(written)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures next_retry_schedule(delay_ms, result)))]
pub fn next_retry_ms(delay_ms: u64) -> u64 {
    if delay_ms <= 2_500 {
        delay_ms * 2
    } else {
        5_000
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_is_sampled(enabled, read_method, status, identified, read_action, operational_route, result)))]
pub fn sampling_applies(
    enabled: bool,
    read_method: bool,
    status: u16,
    identified: bool,
    read_action: bool,
    operational_route: bool,
) -> bool {
    enabled && read_method && status == 200 && identified && read_action && operational_route
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures one_in_sixteen(identity, result)))]
pub fn sampled_identity(identity: u128) -> bool {
    identity % 16 == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CleanupGate {
    Refused,
    CheckLegacyMutation,
    Proceed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_gate_rule(executing, admission_closed, has_command_claim, result)))]
pub fn cleanup_gate(
    executing: bool,
    admission_closed: bool,
    has_command_claim: bool,
) -> CleanupGate {
    if executing {
        CleanupGate::Refused
    } else if !admission_closed || has_command_claim {
        CleanupGate::Proceed
    } else {
        CleanupGate::CheckLegacyMutation
    }
}

/// The identity of a pending operation changes only on a different sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures new_operation_rule(previous, next, result)))]
pub fn is_new_operation(previous: Option<u64>, next: u64) -> bool {
    match previous {
        None => true,
        Some(old) => old != next,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queued_input_already_admitted(previous@, next@, result)))]
pub fn retains_queued_inputs(previous: &[u64], next: &[u64]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= next.len(),
                  forall |i: int| 0 <= i < index ==> queued_sequence(previous@, next@[i]),
        decreases next.len() - index
    ))]
    while index < next.len() {
        if !contains_sequence(previous, next[index]) {
            #[cfg(verus_keep_ghost)]
            proof! { assert(!queued_sequence(previous@, next@[index as int])); }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == queued_sequence(previous@, sequence)))]
pub fn contains_sequence(previous: &[u64], sequence: u64) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= previous.len(),
                  forall |i: int| 0 <= i < index ==> previous@[i] != sequence,
        decreases previous.len() - index
    ))]
    while index < previous.len() {
        if previous[index] == sequence {
            #[cfg(verus_keep_ghost)]
            proof! { assert(previous@[index as int] == sequence); }
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct NewOperation {
    pub sends_message: bool,
    pub turn_sequence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_cleanup_compatible(operation, active_turn, keeps_queue, adds_first_message, logs_turn_start, logs_owner_message, result)))]
pub fn cleanup_allows_legacy(
    operation: Option<NewOperation>,
    active_turn: Option<u64>,
    keeps_queue: bool,
    adds_first_message: bool,
    logs_turn_start: bool,
    logs_owner_message: bool,
) -> bool {
    if !keeps_queue || adds_first_message || logs_turn_start {
        return false;
    }
    match operation {
        Some(NewOperation {
            sends_message: true,
            ..
        }) => false,
        Some(NewOperation { turn_sequence, .. }) => {
            !logs_owner_message || active_turn == Some(turn_sequence)
        }
        None => !logs_owner_message,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_level_rule(bytes@, result)))]
pub fn binding_level(bytes: &[u8]) -> bool {
    bytes.len() == 2 && bytes[0] == b'l' && (b'1'..=b'5').contains(&bytes[1])
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures target_id_rule(length, maximum, unpadded, dot_segment, has_control, result)))]
pub fn target_id(
    length: usize,
    maximum: usize,
    unpadded: bool,
    dot_segment: bool,
    has_control: bool,
) -> bool {
    length > 0 && length <= maximum && unpadded && !dot_segment && !has_control
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ChannelIdentity<'a> {
    pub record_id: &'a str,
    pub owner: &'a str,
    pub owner_kind: &'a str,
    pub provider: &'a str,
    pub connection_ref: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_binding_rule(expected, stored, channel_record_id, channel_id_len, version, relay_sources, level_valid, result)))]
#[allow(clippy::too_many_arguments)]
pub fn channel_binding_matches(
    expected: ChannelIdentity<'_>,
    stored: ChannelIdentity<'_>,
    channel_record_id: &str,
    channel_id_len: usize,
    version: u64,
    relay_sources: usize,
    level_valid: bool,
) -> bool {
    channel_record_id == expected.record_id
        && stored.record_id == expected.record_id
        && stored.owner == expected.owner
        && stored.owner_kind == expected.owner_kind
        && stored.provider == expected.provider
        && level_valid
        && version > 0
        && channel_id_len > 0
        && channel_id_len <= 512
        && (expected.connection_ref.is_some() || relay_sources == 1)
        && stored.connection_ref == expected.connection_ref
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_owner_rule(post, organization, personal_creation, result)))]
pub fn creation_owner_allowed(post: bool, organization: bool, personal_creation: bool) -> bool {
    !(post && organization && personal_creation)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delegated_request_rule(read, route_allowed, has_key, key_len, key_graphic, result)))]
pub fn delegated_request_allowed(
    read: bool,
    route_allowed: bool,
    has_key: bool,
    key_len: usize,
    key_graphic: bool,
) -> bool {
    if !route_allowed {
        return false;
    }
    read || (has_key && key_len != 0 && key_len <= 256 && key_graphic)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContinuationStatus {
    Deliver,
    Poll,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures continuation_status_rule(status, result)))]
pub fn continuation_status(status: Option<&str>) -> ContinuationStatus {
    use crate::response_text::matches_reply_tag;
    #[cfg(verus_keep_ghost)]
    proof! {
        reveal_strlit("completed");
        reveal_strlit("failed");
        reveal_strlit("incomplete");
        reveal_strlit("queued");
        reveal_strlit("in_progress");
    }
    if matches_reply_tag(status, "completed")
        || matches_reply_tag(status, "failed")
        || matches_reply_tag(status, "incomplete")
    {
        ContinuationStatus::Deliver
    } else if matches_reply_tag(status, "queued") || matches_reply_tag(status, "in_progress") {
        ContinuationStatus::Poll
    } else {
        ContinuationStatus::Unavailable
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures personal_creation_route_rule(parts@, result)))]
pub fn personal_creation_route(parts: &[&str]) -> bool {
    if parts.len() < 4 || parts[0] != "" || parts[1] != "api" || parts[2] != "v1" {
        return false;
    }
    let resource = parts[3];
    match parts.len() {
        4 => {
            resource == "sandboxes"
                || resource == "agent-profiles"
                || resource == "workspace-profiles"
                || resource == "sandbox-profiles"
                || resource == "event-worker-profiles"
        }
        7 => resource == "marketplace" && parts[6] == "fork",
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteDisposition {
    Deleted,
    Forbidden,
    Conflict,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_rule(status, protocol, result)))]
pub fn deletion_disposition(status: u16, protocol: bool) -> DeleteDisposition {
    match status {
        401 | 403 => DeleteDisposition::Forbidden,
        200 | 204 | 404 => {
            if protocol {
                DeleteDisposition::Deleted
            } else {
                DeleteDisposition::Unavailable
            }
        }
        409 => DeleteDisposition::Conflict,
        _ => DeleteDisposition::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures effect_custody_rule(identity, work, wall_live, monotonic_live, result)))]
pub fn effect_is_current(
    identity: bool,
    work: bool,
    wall_live: bool,
    monotonic_live: bool,
) -> bool {
    identity && work && wall_live && monotonic_live
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReservationProtocol {
    Legacy,
    Bounded,
    Conflict,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures effect_protocol_rule(protocol, result)))]
pub fn effect_protocol(protocol: Option<u8>) -> ReservationProtocol {
    match protocol {
        Some(0) => ReservationProtocol::Legacy,
        Some(1) => ReservationProtocol::Bounded,
        _ => ReservationProtocol::Conflict,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marker_presence_rule(markers@, result)))]
pub fn retains_channel_storage(markers: &[bool]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= markers.len(),
                  forall |i: int| 0 <= i < index ==> !markers@[i],
        decreases markers.len() - index
    ))]
    while index < markers.len() {
        if markers[index] {
            #[cfg(verus_keep_ghost)]
            proof! { assert(markers@[index as int]); }
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures canonical_route_segment_rule(bytes@, result)))]
pub fn canonical_route_segment(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(),
            forall |i: int| 0 <= i < index ==> canonical_segment_byte(bytes@[i]),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !((b'0'..=b'9').contains(&byte)
            || (b'A'..=b'Z').contains(&byte)
            || (b'a'..=b'z').contains(&byte)
            || byte == b'_'
            || byte == b'-')
        {
            #[cfg(verus_keep_ghost)]
            proof! { assert(!canonical_segment_byte(bytes@[index as int])); }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_status_rule(status, result)))]
pub fn audit_status_allowed(status: u16) -> bool {
    status == 101 || (200..=599).contains(&status)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_route_rule(unknown, bytes@, result)))]
pub fn audit_route_allowed(unknown: bool, bytes: &[u8]) -> bool {
    if unknown {
        return true;
    }
    if bytes.is_empty() || bytes.len() > 256 || bytes[0] != b'/' {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant !unknown,
            index <= bytes.len(),
            forall |i: int| 0 <= i < index ==> audit_route_byte(bytes@[i]),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !((b'0'..=b'9').contains(&byte)
            || (b'A'..=b'Z').contains(&byte)
            || (b'a'..=b'z').contains(&byte)
            || matches!(byte, b'/' | b'{' | b'}' | b'*' | b'-' | b'.' | b'_'))
        {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(!audit_route_byte(bytes@[index as int]));
                assert(!(forall |i: int| 0 <= i < bytes@.len() ==> audit_route_byte(bytes@[i])));
                assert(audit_route_rule(unknown, bytes@, false));
            }
            return false;
        }
        index += 1;
    }
    true
}
