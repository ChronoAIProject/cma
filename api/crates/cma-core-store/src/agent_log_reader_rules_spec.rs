verus! {

pub open spec fn compatibility_page_size(limit: u16, result: bool) -> bool {
    result == (1 <= limit <= 200)
}

pub open spec fn authorized_agent_end(after: u64, authorized: u64, limit: u16, end: u64) -> bool {
    let requested = after as int + limit as int;
    &&& end <= authorized
    &&& end as int <= requested
    &&& (end == authorized || end as int == requested)
}

pub open spec fn admissible_agent_range(after: i64, through: i64, captured: i64,
    maximum: i64, result: bool) -> bool {
    let common_upper = if captured < maximum { captured } else { maximum };
    result == (after <= through <= common_upper)
}

pub open spec fn agent_active_proof(enabled: bool, after: u64, end: u64, active: u64, result: bool) -> bool {
    result == (enabled && !(end < active && after != end))
}

pub open spec fn requested_agent_row(after: u64, end: u64, seq: u64, result: bool) -> bool {
    result == (after as int + 1 <= seq <= end)
}

pub open spec fn agent_point_retry_window(after: u64, through: u64, result: Option<u64>) -> bool {
    let rows = through as int - after as int;
    if rows <= 1 {
        result is None
    } else {
        result matches Some(end) && end as int - after as int == rows / 2
    }
}

pub open spec fn sealed_agent_prefix(after: u64, through: u64, active: u64, result: bool) -> bool {
    result == (after as int + 1 <= through < active)
}

pub open spec fn agent_creation_lineage(seq: u64, workspace: &str, worktree: &str,
    expected_workspace: &str, expected_worktree: &str, result: bool) -> bool {
    result == (seq == 1 && (workspace@, worktree@) == (expected_workspace@, expected_worktree@))
}

pub open spec fn containing_agent_seal(identity: bool, first: i64, last: i64, ordinal: i64,
    active: i64, seq: i64, result: bool) -> bool {
    let offset = seq as int - first as int;
    let span = last as int - first as int;
    result == (identity && 0 <= offset <= span && ordinal < active)
}

pub open spec fn neighboring_agent_seals(ordinal: i64, active: i64, result: SealNeighbors) -> bool {
    &&& (result.previous is Some) == (ordinal > 0)
    &&& (result.previous matches Some(previous) && previous as int + 1 == ordinal)
        || (result.previous is None)
    &&& (result.next_seal is None) == (ordinal as int + 1 == active)
    &&& (result.next_seal matches Some(next) && ordinal as int + 1 == next)
        || (result.next_seal is None)
}

pub open spec fn legacy_agent_for_sidecars(legacy: bool, marked: bool, agent_id: Option<&str>, result: Option<&str>) -> bool {
    &&& (result is Some) == (legacy && !marked && agent_id is Some)
    &&& (result is Some) ==> result == agent_id
}

pub open spec fn agent_sidecar_field(name: &str, policy: &str, heads: &str,
    projections: &str, result: Option<&str>) -> bool {
    let direct = name@ == heads@ || name@ == projections@;
    let global = name@ == policy@;
    &&& (result is None) == global
    &&& (result matches Some(field) && field@ == "_id"@) == (!global && direct)
    &&& (result matches Some(field) && field@ == "agent_id"@) == (!global && !direct)
}

pub open spec fn acknowledged_agent_audit(observed: i64, expected: i64, clean: bool, concern: bool, result: bool) -> bool {
    result == ((observed, clean, concern) == (expected, true, false))
}

pub open spec fn segment_scan_range(start: i64, end: i64, maximum: i64, result: bool) -> bool {
    let distance = end as int - start as int;
    result == (0 <= distance < maximum)
}

pub open spec fn agent_source_row(owner: bool, sequence: Option<i64>, expected: i64,
    end: i64, created: bool, result: SourceRow) -> bool {
    let matches_position = owner && expected <= end && sequence == Some(expected);
    &&& (result is SequenceConflict) == !matches_position
    &&& (result is Accepted) == (matches_position && (created <==> expected == 1))
}

pub open spec fn segment_scan_bytes(bytes: i64, size: i64, maximum: i64, result: Option<i64>) -> bool {
    let total = bytes as int + size as int;
    &&& (result is Some) == (size <= 16_777_216 && i64::MIN <= total <= i64::MAX && total <= maximum)
    &&& (result matches Some(observed) ==> observed as int == total)
}

pub open spec fn legacy_agent_prefix_state(head: u64, revision: u64, captured_head: u64,
    captured_revision: u64, result: LegacyPrefixState) -> bool {
    let within = head <= captured_head && revision <= captured_revision;
    &&& (result is Ahead) == !within
    &&& (result is Current) == ((head, revision) == (captured_head, captured_revision))
}

pub open spec fn legacy_agent_prefix_shape(e: &LegacyPrefixEvidence, max_entries: u64,
    max_bytes: usize, result: bool) -> bool {
    result == (e.history_matches
        && (e.entries, e.through) == (e.head, e.head)
        && e.head <= max_entries
        && e.bytes <= max_bytes
        && (e.head == 0 ==> (e.bytes, e.zero_head_hash) == (0, true)))
}

pub open spec fn retained_turn_range(turn: u64, head: u64, result: bool) -> bool {
    result == (1 <= turn <= head)
}

pub open spec fn retained_turn_evidence(turn: u64, owner: bool, sequence: u64,
    start: Option<u64>, result: bool) -> bool {
    result == (owner && (sequence, start) == (turn, Some(turn)))
}

}
