//! Open-session decisions independent of the bridge lock and native replies.

use crate::OpenKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("bridge_open_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NativeOpenEffects<'a> {
    pub remove_thread: Option<&'a str>,
    pub alive: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures native_open_effects_rule(thread, process_alive, closed, &result),
))]
pub fn native_open_effects(
    thread: Option<&str>,
    process_alive: bool,
    closed: bool,
) -> NativeOpenEffects<'_> {
    NativeOpenEffects {
        remove_thread: thread,
        alive: process_alive && !closed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures keep_open_record_rule(stored, removed, result)))]
pub fn keep_open_record(stored: &str, removed: &str) -> bool {
    stored != removed
}

/// Once the count exceeds one, no later completion may recover eligibility.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_open_count_rule(previous, result)))]
pub fn counted_native_open(previous: usize) -> usize {
    previous.saturating_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SessionLoadPlan {
    pub fetch_models: bool,
    pub defer_metadata: bool,
    pub publish_history: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures session_load_plan_rule(kind, startup_verify, &result),
))]
pub fn plan_session_load(kind: OpenKind, startup_verify: Option<bool>) -> SessionLoadPlan {
    let ordinary = !matches!(startup_verify, Some(true));
    SessionLoadPlan {
        fetch_models: ordinary,
        defer_metadata: ordinary,
        publish_history: matches!(kind, OpenKind::Load),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures opened_thread_rule(history, resumed, result)))]
pub fn select_opened_thread<T>(history: Option<T>, resumed: Option<T>) -> Option<T> {
    match history {
        Some(thread) => Some(thread),
        None => resumed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures configured_provider_rule(raw, result)))]
pub fn configured_provider(raw: Option<&str>) -> Option<&str> {
    match raw {
        Some(name) if !name.is_empty() => Some(name),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_title_rule(raw, result)))]
pub fn has_session_title(raw: Option<&str>) -> bool {
    matches!(raw, Some(name) if !name.is_empty() && name != "New Agent")
}
