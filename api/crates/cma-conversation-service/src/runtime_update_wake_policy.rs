//! Admission rules for owner-routed manual runtime update wake hints.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_update_wake_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalWake {
    AlreadyQueued,
    Insert,
    Full,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_HELD_UPDATES: usize = 1024;

// Rule — A duplicate remains admitted even at capacity. A new hint needs an available slot.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures local_runtime_wake_rule(seen, held, plan)))]
pub fn local_runtime_wake(seen: bool, held: usize) -> LocalWake {
    if seen {
        LocalWake::AlreadyQueued
    } else if held >= MAX_HELD_UPDATES {
        LocalWake::Full
    } else {
        LocalWake::Insert
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OpenRuntimeUpdate<'a> {
    pub target_version: &'a str,
    pub automatic: bool,
    pub started: bool,
    pub failed: bool,
}

// Rule — Only an open manual update with no recorded start or failure supplies its exact target.
#[cfg_attr(verus_keep_ghost, verus_spec(target => ensures queued_runtime_wake_target_rule(open, target)))]
pub fn queued_runtime_wake_target(open: Option<OpenRuntimeUpdate<'_>>) -> Option<&str> {
    match open {
        Some(request) if !request.automatic && !request.started && !request.failed => {
            Some(request.target_version)
        }
        _ => None,
    }
}

// Rule — A wake needs a nonempty Sandbox ID and a nonempty request of at most 128 UTF-8 bytes without control characters.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures runtime_wake_hint_valid_rule(sandbox, request, valid)))]
pub fn runtime_wake_hint_valid(sandbox: &str, request: &str) -> bool {
    !sandbox.is_empty()
        && !request.is_empty()
        && request.as_bytes().len() <= 128
        && !request.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(control: bool => ensures control == runtime_wake_control(ch)))]
            |ch: char| ch <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&ch),
        )
}
