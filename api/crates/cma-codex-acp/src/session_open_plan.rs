#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("session_open_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenKind {
    New,
    Load,
    Resume,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PendingOpen<'a, B, R> {
    pub kind: OpenKind,
    pub thread_id: Option<&'a str>,
    pub native_calls: usize,
    pub invalid: bool,
    pub binding: Option<B>,
    pub carried: Option<R>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum NativeOpenPlan<B, R> {
    Invalidate,
    Count(Option<(OpenKind, B, Option<R>)>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_open_plan(&pending, native_kind, thread_id, process_alive, result)))]
pub fn plan_native_open<B, R>(
    pending: PendingOpen<'_, B, R>,
    native_kind: OpenKind,
    thread_id: Option<&str>,
    process_alive: bool,
) -> NativeOpenPlan<B, R> {
    let kind_matches = match pending.kind {
        OpenKind::New => matches!(native_kind, OpenKind::New),
        OpenKind::Load | OpenKind::Resume => matches!(native_kind, OpenKind::Resume),
    };
    if !kind_matches {
        return NativeOpenPlan::Invalidate;
    }
    if let Some(expected) = pending.thread_id {
        match thread_id {
            Some(actual) if actual == expected => (),
            _ => return NativeOpenPlan::Invalidate,
        }
    }
    let eligible = !pending.invalid && pending.native_calls == 0 && process_alive;
    let evidence = match pending.binding {
        Some(binding) if eligible => Some((pending.kind, binding, pending.carried)),
        _ => None,
    };
    NativeOpenPlan::Count(evidence)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures history_read_rule(kind, has_inline_turns, result)))]
pub fn needs_history_read(kind: OpenKind, has_inline_turns: bool) -> bool {
    matches!(kind, OpenKind::Load) && !has_inline_turns
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SessionHistory<T> {
    pub thread: Option<T>,
    pub replay: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_history_rule(kind, read_thread, resume_thread, &result)))]
pub fn plan_session_history<T>(
    kind: OpenKind,
    read_thread: Option<T>,
    resume_thread: Option<T>,
) -> SessionHistory<T> {
    let thread = if read_thread.is_some() {
        read_thread
    } else {
        resume_thread
    };
    SessionHistory {
        replay: matches!(kind, OpenKind::Load) && thread.is_some(),
        thread,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SessionVersion {
    pub generation: u64,
    pub instance: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queued_session_rule(invalid, closing, &expected, &now, result)))]
pub fn queued_session_valid(
    invalid: bool,
    closing: bool,
    expected: SessionVersion,
    now: SessionVersion,
) -> bool {
    !invalid
        && !closing
        && expected.generation == now.generation
        && expected.instance == now.instance
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures record_workspace_rule(expected, observed, result)))]
pub fn record_workspace_matches(expected: &str, observed: Option<&str>) -> bool {
    matches!(observed, Some(cwd) if expected == cwd)
}
