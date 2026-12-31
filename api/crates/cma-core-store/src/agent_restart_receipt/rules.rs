//! Decide whether the recorded connection of a restarted Agent may be used again.
use cma_sandbox_domain::status::AgentStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The recorded connection of an Agent, as its caller may use it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Connection<V> {
    Absent,
    Refused,
    Stored(V),
}

// Rule — Only an unchanged Agent gets its recorded connection, and only while it is ready, working, waiting for an approval or paused.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_connection_rule(unchanged, stored, status, result)))]
pub fn recorded_connection<V>(
    unchanged: bool,
    stored: Option<V>,
    status: AgentStatus,
) -> Connection<V> {
    if !unchanged {
        return Connection::Refused;
    }
    match (stored, status) {
        (None, _) => Connection::Absent,
        (
            Some(value),
            AgentStatus::Ready
            | AgentStatus::Working
            | AgentStatus::WaitingApproval
            | AgentStatus::Paused,
        ) => Connection::Stored(value),
        (Some(_), _) => Connection::Refused,
    }
}

// Rule — A present runtime is known only by its generation, its boot and its attached Home together.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_runtime_rule(generation, boot, home, result)))]
pub fn retained_runtime<H>(
    generation: Option<u64>,
    boot: Option<&str>,
    home: Option<H>,
) -> Option<(u64, &str, H)> {
    match (generation, boot, home) {
        (Some(generation), Some(boot), Some(home)) => Some((generation, boot, home)),
        _ => None,
    }
}

// Rule — A connection is used again only for the conversation that its Agent still has.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_conversation_rule(open, agent, result)))]
pub fn resumes_conversation(open: Option<&str>, agent: Option<&str>) -> bool {
    match (open, agent) {
        (Some(open), Some(agent)) => open == agent,
        _ => false,
    }
}
