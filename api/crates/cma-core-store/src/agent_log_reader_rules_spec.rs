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

}
