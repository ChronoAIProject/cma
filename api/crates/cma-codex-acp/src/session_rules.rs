//! Admission and state transitions for the bridge's native process and close fences.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("session_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InitPhase<T> {
    Idle,
    Starting,
    Ready(T),
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures init_should_queue_rule(state, result)))]
pub fn init_should_queue<T>(state: &InitPhase<T>) -> bool {
    matches!(state, InitPhase::Idle | InitPhase::Failed)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures init_finished_rule(&outcome, &result)))]
pub fn init_finished<T>(outcome: Result<T, ()>) -> InitPhase<T> {
    match outcome {
        Ok(process) => InitPhase::Ready(process),
        Err(()) => InitPhase::Failed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures init_can_read_rule(state, result)))]
pub fn init_can_read<T>(state: &InitPhase<T>) -> bool {
    !matches!(state, InitPhase::Starting)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures init_process_rule(&state, &result)))]
pub fn init_process<T>(state: InitPhase<T>) -> Option<T> {
    match state {
        InitPhase::Ready(process) => Some(process),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SessionAccess {
    Refreshing,
    ObserveSession,
    Missing,
    Allowed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_access_rule(refreshing, observed, result)))]
pub fn session_access(refreshing: bool, observed: Option<bool>) -> SessionAccess {
    if refreshing {
        return SessionAccess::Refreshing;
    }
    match observed {
        None => SessionAccess::ObserveSession,
        Some(false) => SessionAccess::Missing,
        Some(true) => SessionAccess::Allowed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReleasedCloseFence {
    Missing,
    Remove,
    Keep(usize),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures release_close_fence_rule(observed, result)))]
pub fn release_close_fence(observed: Option<usize>) -> ReleasedCloseFence {
    match observed {
        Some(count) if count > 1 => ReleasedCloseFence::Keep(count - 1),
        Some(_) => ReleasedCloseFence::Remove,
        None => ReleasedCloseFence::Missing,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_closing_rule(observed, result)))]
pub fn session_closing(observed: Option<usize>) -> bool {
    matches!(observed, Some(count) if count != 0)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures purge_persist_rule(observed, result)))]
pub fn purge_completed_persist(observed: Option<bool>) -> bool {
    matches!(observed, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct SessionProbeFields<'a> {
    pub exists: bool,
    pub cwd: Option<&'a str>,
    pub instance: u64,
    pub generation: u64,
    pub closing: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures session_probe_rule(entry, generation, closing, &result),
))]
pub fn session_probe(
    entry: Option<(&str, u64)>,
    generation: Option<u64>,
    closing: bool,
) -> SessionProbeFields<'_> {
    let (exists, cwd, instance) = match entry {
        Some((cwd, instance)) => (true, Some(cwd), instance),
        None => (false, None, 0),
    };
    SessionProbeFields {
        exists,
        cwd,
        instance,
        generation: generation.unwrap_or(0),
        closing,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_config_rule(id, result)))]
pub fn session_config(id: &str) -> SessionConfig<'_> {
    if id == "reasoning_effort" {
        SessionConfig::ReasoningEffort
    } else if id == "model" {
        SessionConfig::Model
    } else {
        SessionConfig::Unknown(id)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SessionConfig<'a> {
    ReasoningEffort,
    Model,
    Unknown(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_request_rule(method, result)))]
pub fn provider_request(method: &str) -> ProviderRequest<'_> {
    if method == "account/chatgptAuthTokens/refresh" {
        ProviderRequest::Refresh
    } else if method == "item/commandExecution/requestApproval"
        || method == "item/fileChange/requestApproval"
    {
        ProviderRequest::Approval(method)
    } else {
        ProviderRequest::Unknown(method)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProviderRequest<'a> {
    Refresh,
    Approval(&'a str),
    Unknown(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_exact_name_rule(names@, requested, result)))]
pub fn first_exact_name(names: &[&str], requested: &str) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= names.len(),
            forall |prior: int| 0 <= prior < index ==> (#[trigger] names@[prior])@ != requested@,
        decreases names.len() - index,
    ))]
    while index < names.len() {
        if names[index] == requested {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reasoning_effort_rule(cache, value, result)))]
pub fn allows_reasoning_effort(cache: Option<&[&str]>, value: &str) -> bool {
    match cache {
        Some(efforts) => efforts.is_empty() || first_exact_name(efforts, value).is_some(),
        None => value == "low" || value == "medium" || value == "high" || value == "xhigh",
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initialize_admission_rule(previously_initialized, result)))]
pub fn initialize_admitted(previously_initialized: bool) -> bool {
    !previously_initialized
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_instance_rule(selected, observed, result)))]
pub fn same_session_instance(selected: u64, observed: u64) -> bool {
    selected == observed
}
