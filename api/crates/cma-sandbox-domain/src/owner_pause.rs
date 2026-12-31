//! Credit decisions for owner Pause and retained Revive admission.

use crate::{status::SandboxStatus, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("owner_pause_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum OwnerPauseCause<'a> {
    CreditStop(CreditPauseEpisode<'a>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct CreditPauseEpisode<'a> {
    person: &'a str,
    service: &'a str,
    restricted_since_revision: u64,
}

// Rule — Carry the positive episode from the standing observation if it is no later than that observation's revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures credit_pause_cause_rule(person, service, standing_revision, episode, result)
))]
pub fn credit_pause_cause<'a>(
    person: &'a str,
    service: &'a str,
    standing_revision: u64,
    episode: Option<u64>,
) -> Option<OwnerPauseCause<'a>> {
    let episode = episode?;
    if episode == 0 || episode > standing_revision {
        return None;
    }
    Some(OwnerPauseCause::CreditStop(CreditPauseEpisode {
        person,
        service,
        restricted_since_revision: episode,
    }))
}

impl CreditPauseEpisode<'_> {
    // Rule — Project the billed person, service and original restriction revision as one episode key.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures credit_pause_key_rule(self, result)
    ))]
    pub fn key(&self) -> (&str, &str, u64) {
        (self.person, self.service, self.restricted_since_revision)
    }
}

// Rule — Preflight a new Revive, an executing Pause with its runtime still present, or a running Revive with a pending recovery Pause.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures revive_may_write_rule(status, phase, has_runtime, resume_pause, result)
))]
pub fn revive_may_write(
    status: SandboxStatus,
    phase: Option<OpExecPhase>,
    has_runtime: bool,
    resume_pause: bool,
) -> bool {
    match status {
        SandboxStatus::Paused => true,
        SandboxStatus::Pausing => has_runtime && matches!(phase, Some(OpExecPhase::Executing)),
        SandboxStatus::Reviving => resume_pause && phase.is_some(),
        _ => false,
    }
}
