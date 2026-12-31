use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn history_window_rule(loser: i64, admissions: i64, capacity: i64, result: Window) -> bool {
    let n = admissions as int - loser;
    let fits = i64::MIN <= n <= i64::MAX;
    &&& (result is Invalid <==> !fits)
    &&& (result is Refuse <==> fits && !(0 <= n <= capacity))
    &&& (result is Empty <==> n == 0 && capacity >= 0)
    &&& (result is Read <==> 1 <= n <= capacity)
    &&& (result is Read ==> result == Window::Read(n as i64))
}

pub open spec fn history_length_rule(actual: i64, expected: i64, result: bool) -> bool {
    result <==> actual as int - expected == 0
}

pub open spec fn admission_at_rule(loser: i64, offset: i64, stored: i64, result: Option<bool>) -> bool {
    let rank = loser as int + 1 + offset;
    &&& (result is Some <==> loser < i64::MAX && i64::MIN <= rank <= i64::MAX)
    &&& (result == Some(true) <==> loser < i64::MAX && stored as int - loser == offset as int + 1)
}

pub open spec fn purge_identity_rule(actual: &str, operation: &str, slot: &str, requested: &str, result: bool) -> bool {
    result <==> (actual@, slot@) == (operation@, requested@)
}

pub open spec fn closing_barrier_rule(barrier: i64, blocked: i64, result: Option<i64>) -> bool {
    &&& (result is Some <==> blocked == 1 && barrier > 0)
    &&& (result is Some ==> 0 <= result->Some_0 && result->Some_0 as int + 1 == barrier)
}

pub open spec fn active_purge_rule(operation: &str, requested: &str, rank: i64, active: i64, result: bool) -> bool {
    result <==> (operation@, rank) == (requested@, active)
}

pub open spec fn purge_lineage_rule(origin: u64, stored: u64, fenced: u64, rank: i64, actual: i64, purge: i64, result: bool) -> bool {
    result <==> ((origin, rank) == (stored, actual) && origin <= fenced && rank < purge)
}

pub open spec fn permit_coordinates_rule(workspace: &str, slot: &str, requested_workspace: &str, requested_slot: &str, result: bool) -> bool {
    result <==> (workspace@, slot@) == (requested_workspace@, requested_slot@)
}

pub open spec fn removal_action_rule(evidence: i64, current: Option<(i64, i64)>, result: Removal) -> bool {
    let newer = current is Some && current->Some_0.0 > evidence;
    let uncertain = newer && current->Some_0.0 as int - evidence == 1 && current->Some_0.1 != 0;
    &&& (result is Retain <==> !newer)
    &&& (result is QueryPending <==> uncertain)
    &&& (result is Superseded <==> newer && !uncertain)
}


pub open spec fn later_evidence_rule(row: Admission<'_>, barriers: (i64,i64), active: Option<&str>, result: Evidence) -> bool {
    let scoped = (row.sandbox_barrier, row.workspace_barrier) == barriers;
    let selected = active is Some && active->Some_0@ == row.operation@;
    let purge = row.action@ == "purge_agent_slot"@ && row.boot_id is None
        && crate::enforcement::same_bytes(row.generation@, b"\0\0\0\0\0\0\0\0"@);
    let committed = !selected && row.terminal_rank is Some && row.outcome is Some;
    let pending = scoped && selected && purge && row.state == 1 && row.terminal_rank is None && row.outcome is None;
    let completed = scoped && committed && purge && row.state == 2;
    let refused = scoped && committed && row.action@ == "open_agent_complete"@ && row.state == 3;
    &&& (result is Pending <==> pending)
    &&& (result is DecodePurge <==> completed)
    &&& (result is DecodeRefusal <==> refused)
    &&& (result is Reject <==> !(pending || completed || refused))
}

pub open spec fn retained_loser_rule(action: &str, state: i64, sandbox: i64, workspace: i64, expected: (i64, i64), result: bool) -> bool {
    result <==> ((action@, sandbox, workspace) == ("open_agent_complete"@, expected.0, expected.1) && (state == 1 || state == 3))
}

pub open spec fn cleanup_origin_rule(store: &str, current_store: &str, generation: u64, current: u64, fenced: u64, origin: u64, result: bool) -> bool {
    result <==> (store@ == current_store@ && 1 <= generation <= current && fenced != 0 && origin != 0)
}

pub open spec fn boot_lineage_rule(generation: &[u8], boot: Option<&str>, expected: u64, result: Option<bool>) -> bool {
    let legacy = crate::enforcement::same_bytes(generation@, b"\0\0\0\0\0\0\0\0"@);
    let decoded = generation@.len() == 8 && crate::enforcement::fence_value(generation@) > 0;
    let current = !legacy && boot is Some;
    &&& (result is None <==> current && !decoded)
    &&& (result == Some(true) <==> (legacy && boot is None) || (current && decoded && crate::enforcement::fence_value(generation@) == expected))
}

pub open spec fn matching_barriers_rule(sandbox: i64, workspace: i64, expected: (i64, i64), result: bool) -> bool {
    result <==> (sandbox as int - expected.0 == 0 && workspace as int - expected.1 == 0)
}


pub open spec fn refusal_matches_rule(
    fence: crate::mutation_receipt::FenceView<'_>, scope: (&str,&str,&str),
    receipt: (&str,u64,i64,i64,i64), ceilings: (u64,u64), result: bool,
) -> bool {
    let owner = (fence.store_id@, fence.workspace_id@, fence.slot_id@);
    let recorded = (fence.operation@, fence.originating_fence, fence.sandbox_barrier, fence.workspace_barrier, fence.admission_rank);
    result <==> (owner == (scope.0@,scope.1@,scope.2@)
        && recorded == (receipt.0@,receipt.1,receipt.2,receipt.3,receipt.4)
        && 1 <= fence.generation <= ceilings.0
        && receipt.1 <= fence.fenced_at <= ceilings.1)
}

}
