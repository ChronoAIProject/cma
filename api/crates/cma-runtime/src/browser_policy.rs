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
