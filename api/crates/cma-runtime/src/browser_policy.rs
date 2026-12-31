//! Browser session admission and mediator retention.

use crate::enforcement::exact_bytes;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("browser_policy_spec.rs");

/// Bind the request to the same Sandbox generation and process boot.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures browser_runtime_rule(sandbox@, runtime_sandbox@, generation, runtime_generation, boot@, runtime_boot@, accepted)))]
pub fn browser_runtime_matches(
    sandbox: &[u8],
    runtime_sandbox: &[u8],
    generation: u64,
    runtime_generation: u64,
    boot: &[u8],
    runtime_boot: &[u8],
) -> bool {
    exact_bytes(sandbox, runtime_sandbox)
        && generation == runtime_generation
        && exact_bytes(boot, runtime_boot)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BrowserLaunch {
    AgentAbsent,
    Capacity,
    Start,
}

/// An absent Agent takes precedence over a full Sandbox browser slot.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures browser_launch_rule(agent_present, active_browsers, action)))]
pub fn browser_launch(agent_present: bool, active_browsers: usize) -> BrowserLaunch {
    if !agent_present {
        BrowserLaunch::AgentAbsent
    } else if active_browsers != 0 {
        BrowserLaunch::Capacity
    } else {
        BrowserLaunch::Start
    }
}

/// A closed transport or a completed disable settles the tracked mediator.
#[cfg_attr(verus_keep_ghost, verus_spec(remove => ensures browser_eviction_rule(transport_closed, disable, completed, remove)))]
pub fn browser_evict(transport_closed: bool, disable: bool, completed: bool) -> bool {
    transport_closed || (disable && completed)
}

/// Start a mediator only for an enable request without an existing instance.
#[cfg_attr(verus_keep_ghost, verus_spec(start => ensures browser_start_rule(enable, has_instance, start)))]
pub fn browser_needs_start(enable: bool, has_instance: bool) -> bool {
    enable && !has_instance
}

/// Maximum size of a newline-terminated mediator reply.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const BROWSER_REPLY_LIMIT: u64 = 360_000;

/// Keep the original cap even if an interrupted read already filled the buffer.
#[cfg_attr(verus_keep_ghost, verus_spec(remaining => ensures browser_reply_remaining_rule(buffered, remaining)))]
pub fn browser_reply_remaining(buffered: u64) -> u64 {
    BROWSER_REPLY_LIMIT.saturating_sub(buffered)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BrowserReply {
    IgnoreOlder,
    Current,
    Refuse,
}

/// Only a reply naming the request in flight may supply a value or error.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures browser_reply_rule(expected, actual, action)))]
pub fn browser_reply(expected: u64, actual: u64) -> BrowserReply {
    if actual < expected {
        BrowserReply::IgnoreOlder
    } else if actual == expected {
        BrowserReply::Current
    } else {
        BrowserReply::Refuse
    }
}

/// Project mediator diagnostics onto the fixed public browser error codes.
#[cfg_attr(verus_keep_ghost, verus_spec(code => ensures browser_mediator_code_rule(error@, code)))]
pub fn browser_mediator_code(error: &[u8]) -> &'static str {
    if exact_bytes(error, b"browser_control_conflict")
        || exact_bytes(error, b"browser_operation_unknown")
    {
        "browser_control_conflict"
    } else if exact_bytes(error, b"browser_identity") {
        "browser_identity"
    } else if exact_bytes(error, b"browser_control_invalid")
        || exact_bytes(error, b"browser_input_invalid")
    {
        "browser_control_invalid"
    } else {
        "browser_disconnected"
    }
}

/// Bind the browser directory digest input to the state path, boot and Agent slot.
#[cfg_attr(verus_keep_ghost, verus_spec(identity => ensures browser_directory_identity_rule(state_root, boot, agent, identity@)))]
pub fn browser_directory_identity(state_root: &str, boot: &str, agent: &str) -> String {
    let mut identity = state_root.to_owned();
    identity.push_str("\0");
    identity.push_str(boot);
    identity.push_str("\0");
    identity.push_str(agent);
    identity
}

/// Use the launcher PATH supplied by Runtime, with the system fallback when absent.
#[cfg_attr(verus_keep_ghost, verus_spec(path => ensures browser_search_path_rule(configured, path)))]
pub fn browser_search_path(configured: Option<&str>) -> &str {
    match configured {
        Some(path) => path,
        None => "/usr/local/bin:/usr/bin:/bin",
    }
}

/// Translate a known child ID to the existing Unix process-group target.
#[cfg_attr(verus_keep_ghost, verus_spec(target => ensures browser_process_group_rule(child, target)))]
pub fn browser_process_group_target(child: Option<u32>) -> Option<i32> {
    match child {
        Some(pid) if pid <= i32::MAX as u32 => Some(-(pid as i32)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BrowserControlIdentity<'a> {
    pub agent_id: &'a str,
    pub boot_id: &'a str,
    pub context_id: String,
}

/// Bind the receipt to the requesting Agent and boot, and the mediator's string context.
#[cfg_attr(verus_keep_ghost, verus_spec(identity =>
    ensures browser_control_identity_rule(agent_id, boot_id, context_id, identity)
))]
pub fn browser_control_identity<'a>(
    agent_id: &'a str,
    boot_id: &'a str,
    context_id: Option<&str>,
) -> Option<BrowserControlIdentity<'a>> {
    match context_id {
        Some(context_id) => Some(BrowserControlIdentity {
            agent_id,
            boot_id,
            context_id: context_id.to_owned(),
        }),
        None => None,
    }
}
