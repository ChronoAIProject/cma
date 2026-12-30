verus! {
pub(super) open spec fn elapsed_rule(now: i64, accepted: i64, age: u64) -> bool {
    age as int == if now <= accepted { 0int } else { now as int - accepted as int }
}

pub(super) open spec fn qualifies_rule(attempts: u32, age: u64, emit: bool) -> bool {
    (!emit) == (attempts < 5 && age <= 900_000)
}

pub(super) open spec fn claim_due_rule(elapsed: u128, due: bool) -> bool {
    (!due) == (elapsed < 60_000)
}

pub(super) open spec fn agent_phase_rule(phase: &str, label: &str) -> bool {
    let recognized = set!["queued"@, "sandbox_ready"@, "key_scope_ready"@,
                          "workspace_runtime"@, "agent_startup"@];
    &&& recognized.contains(phase@) ==> label@ == phase@
    &&& !recognized.contains(phase@) ==> label@ == "unrecorded"@
}

pub(super) open spec fn agent_step_rule(step: &str, label: &str) -> bool {
    let recognized = set!["running"@, "ready"@, "failed"@];
    &&& recognized.contains(step@) ==> label@ == step@
    &&& !recognized.contains(step@) ==> label@ == "unrecorded"@
}
}

verus! {
pub(super) open spec fn lower_hex(byte: u8) -> bool {
    (0x30 <= byte <= 0x39) || (0x61 <= byte <= 0x66)
}

pub(super) open spec fn agent_id_rule(id: &[u8], valid: bool) -> bool {
    valid == (id@.len() == 32 && forall|j: int| 0 <= j < 32 ==> lower_hex(#[trigger] id@[j]))
}

pub(super) open spec fn sandbox_id_rule(id: &[u8], valid: bool) -> bool {
    valid == (id@.len() == 36
        && id@[0] == b's' && id@[1] == b'b' && id@[2] == b'x' && id@[3] == b'_'
        && forall|j: int| 4 <= j < 36 ==> lower_hex(#[trigger] id@[j]))
}

pub(super) open spec fn previous_error_rule(typed_limit: bool, legacy_error: bool, label: &str) -> bool {
    &&& (label@ == "sandbox_limit_reached"@) == typed_limit
    &&& (label@ == "unclassified"@) == (!typed_limit && legacy_error)
    &&& (label@ == "none"@) == (!typed_limit && !legacy_error)
}
}

verus! {
pub(super) open spec fn lease_admission_rule(deadline: i64, budget: i64, at: i64) -> bool {
    let exact = deadline as int - budget as int;
    at as int == if exact < i64::MIN as int { i64::MIN as int }
        else if exact > i64::MAX as int { i64::MAX as int } else { exact }
}
}

verus! {
pub(super) open spec fn attempt_number_rule(retries: u32, attempt: u32) -> bool {
    &&& attempt >= retries
    &&& retries < u32::MAX ==> attempt as int - retries as int == 1
}

pub(super) open spec fn dispatch_end_rule(dispatch: Dispatch, end: Option<End>) -> bool {
    &&& (dispatch is Pending) == (end is None)
    &&& (dispatch is Published) == (end is Some && end->Some_0 is Succeeded)
    &&& (dispatch is RolledBack) == (end is Some && end->Some_0 is RolledBack)
}
}
