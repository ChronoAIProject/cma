//! Decisions used by the local lifecycle log, independent of clocks and storage.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures elapsed_rule(now_ms, accepted_ms, result)))]
pub(super) fn age_ms(now_ms: i64, accepted_ms: i64) -> u64 {
    if now_ms < accepted_ms {
        0
    } else {
        (now_ms as i128 - accepted_ms as i128) as u64
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures qualifies_rule(attempts, age_ms, result)))]
pub(super) fn qualifies(attempts: u32, age_ms: u64) -> bool {
    attempts >= 5 || age_ms > 900_000
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_due_rule(elapsed_ms, result)))]
pub(super) fn claim_due(elapsed_ms: u128) -> bool {
    elapsed_ms >= 60_000
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_phase_rule(phase, result)))]
pub(super) fn agent_phase(phase: &str) -> &'static str {
    if phase == "queued" {
        "queued"
    } else if phase == "sandbox_ready" {
        "sandbox_ready"
    } else if phase == "key_scope_ready" {
        "key_scope_ready"
    } else if phase == "workspace_runtime" {
        "workspace_runtime"
    } else if phase == "agent_startup" {
        "agent_startup"
    } else {
        "unrecorded"
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_step_rule(step, result)))]
pub(super) fn agent_step(step: &str) -> &'static str {
    if step == "running" {
        "running"
    } else if step == "ready" {
        "ready"
    } else if step == "failed" {
        "failed"
    } else {
        "unrecorded"
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_id_rule(id, result)))]
pub(super) fn is_agent_id(id: &[u8]) -> bool {
    if id.len() != 32 {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= i <= id.len(), id.len() == 32,
        forall|j: int| 0 <= j < i ==> lower_hex(#[trigger] id@[j]),
        decreases id.len() - i
    ))]
    while i < id.len() {
        let byte = id[i];
        if !((b'0' <= byte && byte <= b'9') || (b'a' <= byte && byte <= b'f')) {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_id_rule(id, result)))]
pub(super) fn is_sandbox_id(id: &[u8]) -> bool {
    if id.len() != 36 || id[0] != b's' || id[1] != b'b' || id[2] != b'x' || id[3] != b'_' {
        return false;
    }
    let mut i = 4;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        4 <= i <= id.len(), id.len() == 36,
        id@[0] == b's', id@[1] == b'b', id@[2] == b'x', id@[3] == b'_',
        forall|j: int| 4 <= j < i ==> lower_hex(#[trigger] id@[j]),
        decreases id.len() - i
    ))]
    while i < id.len() {
        let byte = id[i];
        if !((b'0' <= byte && byte <= b'9') || (b'a' <= byte && byte <= b'f')) {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures previous_error_rule(typed_limit, legacy_error, result)))]
pub(super) fn previous_agent_error(typed_limit: bool, legacy_error: bool) -> &'static str {
    if typed_limit {
        "sandbox_limit_reached"
    } else if legacy_error {
        "unclassified"
    } else {
        "none"
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_admission_rule(deadline, budget_ms, result)))]
pub(super) fn lease_admission_ms(deadline: i64, budget_ms: i64) -> i64 {
    let admitted = deadline as i128 - budget_ms as i128;
    if admitted < i64::MIN as i128 {
        i64::MIN
    } else if admitted > i64::MAX as i128 {
        i64::MAX
    } else {
        admitted as i64
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attempt_number_rule(retries, result)))]
pub(super) fn attempt_number(retries: u32) -> u32 {
    retries.saturating_add(1)
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum End {
    Succeeded,
    Failed,
    RolledBack,
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) enum Dispatch {
    Published,
    RolledBack,
    Pending,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures dispatch_end_rule(dispatch, result)))]
pub(super) fn dispatch_end(dispatch: Dispatch) -> Option<End> {
    match dispatch {
        Dispatch::Published => Some(End::Succeeded),
        Dispatch::RolledBack => Some(End::RolledBack),
        Dispatch::Pending => None,
    }
}
