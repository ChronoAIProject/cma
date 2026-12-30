//! Exact bounded Sandbox worker diagnostic decisions.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("failure_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum InitialRetry {
    Transient,
    ExternalAction,
}

// Rule — Retryable failures initially use transient retry disposition; terminal failures require external action.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_retry_is_transient_rule(retryable, result)))]
pub fn initial_retry_is_transient(retryable: bool) -> InitialRetry {
    if retryable {
        InitialRetry::Transient
    } else {
        InitialRetry::ExternalAction
    }
}

// Rule — The stale-fence refusal is a distinct closed failure class.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stale_fence_rule(class, result)))]
pub fn stale_fence(class: &str) -> bool {
    class == "stale_fence"
}

// White_Space follows Unicode PropList.txt, used by Rust char::is_whitespace and str::trim.
// Rule — Use the fixed diagnostic exactly when the bounded, sanitized value is entirely Unicode whitespace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures use_generic_detail_rule(filtered, result)))]
pub fn use_generic_detail(filtered: &[char]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= filtered.len(),
        forall|i: int| 0 <= i < index ==> #[trigger] diagnostic_whitespace(filtered@[i]),
        decreases filtered.len() - index,
    ))]
    while index < filtered.len() {
        let code = filtered[index] as u32;
        if !matches!(code, 0x0009..=0x000d | 0x0020 | 0x0085 | 0x00a0 |
            0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000)
        {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A pending claim retains its original identity, and unschedulable claims expose only the fixed safe diagnostic.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adapter_claim_rule(unschedulable, pending, result)))]
pub fn adapter_claim(unschedulable: bool, pending: bool) -> (&'static str, bool) {
    let detail = if unschedulable {
        "runtime pod could not be scheduled; original identity retained"
    } else {
        "native claim is not ready; original identity retained"
    };
    (detail, pending)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupFailureKind {
    ExitedBeforeServing,
    OutOfMemory,
    Terminated,
}

// Rule — Startup hold reasons carry only the three fixed public diagnostics.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_detail_rule(kind, result)))]
pub fn startup_detail(kind: StartupFailureKind) -> &'static str {
    match kind {
        StartupFailureKind::ExitedBeforeServing => {
            "runtime startup is held after repeated startup failures (exited_before_serving)"
        }
        StartupFailureKind::OutOfMemory => {
            "runtime startup is held after repeated startup failures (out_of_memory)"
        }
        StartupFailureKind::Terminated => {
            "runtime startup is held after repeated startup failures (terminated)"
        }
    }
}

// Rule — Startup hold retries double the thirty-second floor and cap at five minutes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_hold_delay_rule(attempts, result)))]
pub fn startup_hold_delay(attempts: u32) -> u64 {
    match attempts {
        0 => 30,
        1 => 60,
        2 => 120,
        3 => 240,
        _ => 300,
    }
}

// Rule — The diagnostic includes only the token immediately after the first complete "command" marker, or no token if none is present.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_command_token_rule(tokens, result)))]
pub fn first_command_token(tokens: &[&str]) -> Option<usize> {
    if tokens.len() < 2 {
        return None;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        tokens.len() >= 2,
        0 <= index <= tokens.len() - 1,
        forall |i: int| 0 <= i < index ==> tokens@[i]@ != "command"@,
        decreases tokens.len() - 1 - index,
    ))]
    while index < tokens.len() - 1 {
        if tokens[index] == "command" {
            return Some(index + 1);
        }
        index += 1;
    }
    None
}
