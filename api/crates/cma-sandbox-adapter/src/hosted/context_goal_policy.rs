//! Retained context goal decisions over borrowed session observations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("context_goal_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ContextGoalState<'a> {
    pub session: Option<&'a str>,
    pub safe: bool,
}

// Rule — Only an exact session-info update carries a context goal observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures context_goal_update_kind_rule(observed, result)))]
pub fn context_goal_update_kind(observed: Option<&str>) -> bool {
    matches!(observed, Some(kind) if kind == "session_info_update")
}

// Rule — Only the matching session can use the retained safe state.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures context_goal_safe_rule(observed, session, result)))]
pub fn context_goal_safe(observed: ContextGoalState<'_>, session: &str) -> bool {
    observed.safe && matches!(observed.session, Some(retained) if retained == session)
}

// Rule — A foreign or missing retained session cannot change state. A same-session
// update preserves an active goal's veto even if the new observation is null.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures context_goal_update_rule(retained, session, absent, result)))]
pub fn context_goal_update(
    retained: Option<ContextGoalState<'_>>,
    session: &str,
    absent: bool,
) -> Option<bool> {
    match retained {
        None => Some(absent),
        Some(state) if matches!(state.session, Some(id) if id == session) => {
            Some(absent && state.safe)
        }
        Some(_) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContextReadiness {
    Confirmed,
    InspectTransport,
    Refuse,
}

// Rule — Inspect remotely only when the goal is unobserved and the caller permits transport.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures context_readiness_rule(observed, transport, result)))]
pub fn context_readiness(observed: Option<bool>, transport: bool) -> ContextReadiness {
    match observed {
        Some(true) => ContextReadiness::Confirmed,
        None if transport => ContextReadiness::InspectTransport,
        _ => ContextReadiness::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures context_pending_prompt_rule(rows@, found)))]
pub fn context_pending_prompt(rows: &[bool]) -> bool {
    let mut index = 0usize;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows@.len(), forall |i: int| 0 <= i < index ==> !rows@[i],
        decreases rows@.len() - index,
    ))]
    while index < rows.len() {
        if rows[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(exists |i: int| 0 <= i < rows@.len() && rows@[i]);
            }
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(busy => ensures context_busy_observations_rule(waiters, orphaned, blocked, pending, busy)))]
pub fn context_busy_observations(waiters: usize, orphaned: Option<bool>, blocked: Option<bool>, pending: Option<bool>) -> bool {
    waiters != 0
        || matches!(orphaned, Some(true))
        || matches!(blocked, Some(true))
        || matches!(pending, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures context_receipt_gate_rule(sequence, busy, allowed)))]
pub fn context_receipt_allowed(sequence: u64, busy: Option<bool>) -> bool {
    sequence != 0 && matches!(busy, Some(false))
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures context_local_ready_rule(busy, safe, allowed)))]
pub fn context_local_ready(busy: bool, safe: Option<bool>) -> bool {
    !busy && matches!(safe, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures context_refresh_admitted_rule(busy, safe, allowed)))]
pub fn context_refresh_admitted(busy: bool, safe: Option<bool>) -> bool {
    !busy && !matches!(safe, Some(false))
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures context_refresh_identity_rule(cwd@, model_bytes, valid)))]
pub fn context_refresh_identity_valid(cwd: &[u8], model_bytes: usize) -> bool {
    if cwd.is_empty() || cwd[0] != b'/' || cwd.len() > 4096 || model_bytes == 0 {
        return false;
    }
    let mut index = 0usize;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= cwd@.len(), 0 < cwd@.len() <= 4096, cwd@[0] == b'/', model_bytes > 0,
            forall |i: int| 0 <= i < index ==> cwd@[i] != 0,
        decreases cwd@.len() - index,
    ))]
    while index < cwd.len() {
        if cwd[index] == 0 {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(exists |i: int| 0 <= i < cwd@.len() && cwd@[i] == 0);
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures context_remote_probe_rule(service, goal_absent, allowed)))]
pub fn context_remote_probe_allowed(service: bool, goal_absent: Option<bool>) -> bool {
    service && matches!(goal_absent, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures context_loaded_session_rule(expected, reported, exact)))]
pub fn context_loaded_session_matches(expected: &str, reported: Option<&str>) -> bool {
    match reported {
        None => true,
        Some(session) => session == expected,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RefreshRefusal {
    Busy,
    MissingWriter,
    InvalidIdentity,
    ReloadBusy,
    LoadedDifferentSession,
    ActiveSessionChanged,
    Unconfirmed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefreshError {
    Conflict(&'static str),
    Unsupported(&'static str),
    Rejected(&'static str),
    Unavailable(&'static str),
}

/// Rule — Retain the original diagnostic category and fixed message of each refresh refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures context_refresh_refusal_rule(reason, result)))]
pub fn context_refresh_refusal(reason: RefreshRefusal) -> RefreshError {
    match reason {
        RefreshRefusal::Busy => RefreshError::Conflict("conversation must settle before managed context refresh"),
        RefreshRefusal::MissingWriter => RefreshError::Unsupported("runtime has no retained context writer"),
        RefreshRefusal::InvalidIdentity => RefreshError::Unsupported("retained context identity is invalid"),
        RefreshRefusal::ReloadBusy => RefreshError::Conflict("conversation became busy before managed context reload"),
        RefreshRefusal::LoadedDifferentSession => RefreshError::Rejected("managed refresh loaded another conversation"),
        RefreshRefusal::ActiveSessionChanged => RefreshError::Rejected("managed refresh changed conversation identity"),
        RefreshRefusal::Unconfirmed => RefreshError::Unavailable("managed context refresh is not confirmed"),
    }
}
