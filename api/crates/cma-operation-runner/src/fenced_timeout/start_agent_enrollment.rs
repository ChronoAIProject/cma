//! Read order and admission for the original Agent Open tool request.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("start_agent_enrollment_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StartupToolScopeStep<Parents, Creation> {
    ReadCreation(Parents),
    CheckLineage(Parents, Creation),
    ReadCredential(Parents, Creation),
    Refuse,
}

/// Rule — Require all four lineage observations and valid creation provenance
/// before the lineage check. A failed creation read refuses access.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures startup_tool_scope_result(parents, creation, lineage, step),
))]
pub fn startup_tool_scope_step<Parents: Copy, Creation: Copy, Error>(
    parents: Option<Parents>,
    creation: Option<&Result<Creation, Error>>,
    lineage: Option<bool>,
) -> StartupToolScopeStep<Parents, Creation> {
    use StartupToolScopeStep::*;
    let Some(parents) = parents else {
        return Refuse;
    };
    match creation {
        None => ReadCreation(parents),
        Some(Err(_)) => Refuse,
        Some(Ok(creation)) => match lineage {
            None => CheckLineage(parents, *creation),
            Some(true) => ReadCredential(parents, *creation),
            Some(false) => Refuse,
        },
    }
}

/// Rule — A time before the epoch supplies no timestamp to the credential rule.
#[cfg_attr(verus_keep_ghost, verus_spec(seconds =>
    ensures startup_tool_clock_result(time, seconds),
))]
pub fn startup_tool_clock<Error>(time: Result<u64, Error>) -> Option<u64> {
    match time {
        Ok(seconds) => Some(seconds),
        Err(_) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StartupRetainedToolStep<Agent> {
    ReadIdentity,
    CheckFence(Agent),
    Accept,
    Refuse,
}

/// Rule — Qualify request identity before observing either live or settled
/// attachment authority. No Agent or an unconfirmed fence refuses access.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures startup_retained_tool_result(identity, agent, fence, step),
))]
pub fn startup_retained_tool_step<Agent: Copy>(
    identity: Option<bool>,
    agent: Option<Agent>,
    fence: Option<bool>,
) -> StartupRetainedToolStep<Agent> {
    use StartupRetainedToolStep::*;
    match identity {
        None => ReadIdentity,
        Some(false) => Refuse,
        Some(true) => match (agent, fence) {
            (None, _) => Refuse,
            (Some(agent), None) => CheckFence(agent),
            (Some(_), Some(true)) => Accept,
            (Some(_), Some(false)) => Refuse,
        },
    }
}
