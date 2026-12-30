use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn reservation_fits(current: usize, amount: usize, limit: usize, result: Option<usize>) -> bool {
    let sum = current as int + amount as int;
    match result {
        Some(value) => value as int == sum && sum <= limit,
        None => sum > limit,
    }
}

pub open spec fn sized_record_bytes(current: usize, written: usize, result: usize) -> bool {
    let count = current + written;
    result <= count && (result == count || result == usize::MAX)
}

pub open spec fn next_retry_schedule(previous: u64, result: u64) -> bool {
    &&& result <= 5000
    &&& result <= 2 * previous
    &&& (result == 5000 || result == 2 * previous)
}

pub open spec fn request_is_sampled(enabled: bool, read_method: bool, status: u16, identified: bool, read_action: bool, operational_route: bool, result: bool) -> bool {
    result == ((enabled && identified) && (status == 200 && read_action) && (read_method && operational_route))
}

pub open spec fn one_in_sixteen(identity: u128, result: bool) -> bool {
    result == (identity as int % 16 == 0)
}

pub open spec fn cleanup_gate_rule(executing: bool, admission_closed: bool, has_command_claim: bool, result: CleanupGate) -> bool {
    &&& (result == CleanupGate::Refused) == executing
    &&& (result == CleanupGate::CheckLegacyMutation) == (!executing && admission_closed && !has_command_claim)
}

pub open spec fn new_operation_rule(previous: Option<u64>, next: u64, result: bool) -> bool {
    result == (previous != Some(next))
}

pub open spec fn queued_sequence(previous: Seq<u64>, sequence: u64) -> bool {
    exists |i: int| 0 <= i < previous.len() && previous[i] == sequence
}

pub open spec fn queued_input_already_admitted(previous: Seq<u64>, next: Seq<u64>, result: bool) -> bool {
    result == (forall |i: int| 0 <= i < next.len() ==> queued_sequence(previous, next[i]))
}

pub open spec fn legacy_cleanup_compatible(operation: Option<NewOperation>, active_turn: Option<u64>, keeps_queue: bool, adds_first_message: bool, logs_turn_start: bool, logs_owner_message: bool, result: bool) -> bool {
    let new_input = match operation { Some(op) => op.sends_message, None => false };
    let active_control = exists |op: NewOperation|
        operation == Some(op) && !op.sends_message && active_turn == Some(op.turn_sequence);
    let introduces_work = new_input || !keeps_queue || adds_first_message || logs_turn_start;
    result == (!introduces_work && (logs_owner_message ==> active_control))
}

pub open spec fn binding_level_rule(bytes: Seq<u8>, result: bool) -> bool {
    result == (bytes.len() == 2 && bytes[0] == b'l' && 49 <= bytes[1] <= 53)
}

pub open spec fn binding_level_text_rule(value: &str, result: bool) -> bool {
    binding_level_rule(value.spec_bytes(), result)
}

pub open spec fn target_id_rule(length: usize, maximum: usize, unpadded: bool, dot_segment: bool, has_control: bool, result: bool) -> bool {
    result == !(length == 0 || length > maximum || !unpadded || dot_segment || has_control)
}

pub open spec fn same_connection(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(left), Some(right)) => left@ == right@,
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn channel_binding_rule(expected: ChannelIdentity, stored: ChannelIdentity, channel_record_id: &str, channel_id_len: usize, version: u64, relay_sources: usize, level_valid: bool, result: bool) -> bool {
    let authority = stored.owner@ == expected.owner@ && stored.owner_kind@ == expected.owner_kind@;
    let pinned_route = stored.provider@ == expected.provider@ && same_connection(stored.connection_ref, expected.connection_ref);
    let record = channel_record_id@ == expected.record_id@ && stored.record_id@ == channel_record_id@;
    let valid_observation = 1 <= channel_id_len <= 512 && version != 0 && level_valid;
    let valid_source = expected.connection_ref.is_none() ==> relay_sources == 1;
    result == (record && authority && pinned_route && valid_observation && valid_source)
}

pub open spec fn creation_owner_rule(post: bool, organization: bool, personal_creation: bool, result: bool) -> bool {
    result == ((post && personal_creation) ==> !organization)
}

pub open spec fn delegated_request_rule(read: bool, route_allowed: bool, has_key: bool, key_len: usize, key_graphic: bool, result: bool) -> bool {
    let authenticated_mutation = has_key && 1 <= key_len <= 256 && key_graphic;
    result == (route_allowed && (!read ==> authenticated_mutation))
}

pub open spec fn continuation_status_rule(status: Option<&str>, result: ContinuationStatus) -> bool {
    let deliverable = match status {
        Some(text) => text@ == "completed"@ || text@ == "failed"@ || text@ == "incomplete"@,
        None => false,
    };
    let waiting = match status {
        Some(text) => text@ == "queued"@ || text@ == "in_progress"@,
        None => false,
    };
    &&& (result == ContinuationStatus::Deliver) == deliverable
    &&& (result == ContinuationStatus::Poll) == (!deliverable && waiting)
}

pub open spec fn personal_creation_route_rule(parts: Seq<&str>, result: bool) -> bool {
    let prefix = parts.len() >= 4 && parts[0]@ == ""@ && parts[1]@ == "api"@ && parts[2]@ == "v1"@;
    let personal_root = seq![
        "sandboxes"@, "agent-profiles"@, "workspace-profiles"@, "sandbox-profiles"@, "event-worker-profiles"@
    ].contains(parts[3]@);
    let personal_fork = parts[3]@ == "marketplace"@ && parts[6]@ == "fork"@;
    result == (prefix && (parts.len() == 4 && personal_root || parts.len() == 7 && personal_fork))
}


pub open spec fn deletion_rule(status: u16, protocol: bool, result: DeleteDisposition) -> bool {
    &&& (result == DeleteDisposition::Forbidden) == (status == 401 || status == 403)
    &&& (result == DeleteDisposition::Conflict) == (status == 409)
    &&& (result == DeleteDisposition::Deleted) == (protocol && (status == 200 || status == 204 || status == 404))
}

pub open spec fn effect_custody_rule(saved_bot: &str, observed_bot: &str, work: bool, wall_live: bool, monotonic_live: bool, result: bool) -> bool {
    result == (saved_bot@ == observed_bot@ && work && wall_live && monotonic_live)
}

pub open spec fn effect_protocol_rule(protocol: Option<u8>, result: ReservationProtocol) -> bool {
    &&& (result == ReservationProtocol::Legacy) == (protocol == Some(0))
    &&& (result == ReservationProtocol::Bounded) == (protocol == Some(1))
}

pub open spec fn marker_presence_rule(markers: Seq<bool>, result: bool) -> bool {
    result == (exists |i: int| 0 <= i < markers.len() && markers[i])
}

pub open spec fn canonical_segment_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 45 || byte == 95
}

pub open spec fn canonical_route_segment_rule(bytes: Seq<u8>, result: bool) -> bool {
    result == (bytes.len() > 0 && forall |i: int| 0 <= i < bytes.len() ==> canonical_segment_byte(bytes[i]))
}


pub open spec fn audit_status_rule(status: u16, result: bool) -> bool {
    result == (status == 101 || 2 <= status / 100 <= 5)
}

pub open spec fn audit_route_byte(byte: u8) -> bool {
    canonical_segment_byte(byte) || byte == b'/' || byte == b'{' || byte == b'}'
        || byte == b'*' || byte == b'.'
}

pub open spec fn safe_audit_route_rule(route: &str, result: bool) -> bool {
    audit_route_rule(route@ == "unknown"@, route.spec_bytes(), result)
}

pub open spec fn audit_route_rule(unknown: bool, bytes: Seq<u8>, result: bool) -> bool {
    let shaped = 1 <= bytes.len() <= 256 && bytes[0] == b'/';
    let safe = forall |i: int| 0 <= i < bytes.len() ==> audit_route_byte(bytes[i]);
    result == (unknown || (shaped && safe))
}

}
