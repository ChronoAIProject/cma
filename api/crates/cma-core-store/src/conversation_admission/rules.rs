#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// An absent fence is allowed. A supplied fence must confirm its authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == conversation_fences_rule(settings, execution, trigger)))]
pub fn fences_current(
    settings: Option<bool>,
    execution: Option<bool>,
    trigger: Option<bool>,
) -> bool {
    settings != Some(false) && execution != Some(false) && trigger != Some(false)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitAdmission {
    Proceed,
    RefuseAuthorization,
    RequireRenewal,
}

/// Authority refusal takes precedence. Lease renewal is required only before dispatch of a claimed prompt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures conversation_commit_rule(current, claimed, dispatches_prompt, can_start_prompt, result)))]
pub fn commit_admission(
    current: bool,
    claimed: bool,
    dispatches_prompt: bool,
    can_start_prompt: Option<bool>,
) -> CommitAdmission {
    if !current {
        CommitAdmission::RefuseAuthorization
    } else if claimed && dispatches_prompt && can_start_prompt == Some(false) {
        CommitAdmission::RequireRenewal
    } else {
        CommitAdmission::Proceed
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Eq, PartialEq)]
pub enum ParentRead<'a, T> {
    Absent,
    Read(&'a str),
    Reuse(T),
}

/// Probe the execution snapshot only when admission is also fencing a stored parent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures conversation_probe_rule(execution, has_guard, result)))]
pub fn execution_probe<T>(execution: Option<T>, has_guard: bool) -> Option<T> {
    if has_guard {
        execution
    } else {
        None
    }
}

/// Only an execution snapshot for the guarded Sandbox can replace the direct parent read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures conversation_parent_rule(guard, snapshot, result)))]
pub fn parent_read<'a, T>(
    guard: Option<&'a str>,
    snapshot: Option<(&str, T)>,
) -> ParentRead<'a, T> {
    let Some(guard) = guard else {
        return ParentRead::Absent;
    };
    if let Some((id, parent)) = snapshot {
        if id == guard {
            return ParentRead::Reuse(parent);
        }
    }
    ParentRead::Read(guard)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Eq, PartialEq)]
pub enum ParentAuthority<S, E> {
    Settings(S),
    Execution(E),
    PersonalOwner,
    None,
}

/// Settings authority is first, then execution authority, then the legacy personal policy gate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures conversation_parent_authority_rule(settings, execution, has_claim, has_trigger, result)))]
pub fn parent_authority<S, E>(
    settings: Option<S>,
    execution: Option<E>,
    has_claim: bool,
    has_trigger: bool,
) -> ParentAuthority<S, E> {
    if let Some(settings) = settings {
        ParentAuthority::Settings(settings)
    } else if let Some(execution) = execution {
        ParentAuthority::Execution(execution)
    } else if has_claim && !has_trigger {
        ParentAuthority::PersonalOwner
    } else {
        ParentAuthority::None
    }
}
