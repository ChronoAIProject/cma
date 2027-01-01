//! Which startup, failure and budget hold the first prompt of an Agent belongs to.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Only a start operation identifies a startup. Without a Worktree recovery its own ID and a fence above zero are needed too; a recovered startup takes them from its origin.
#[cfg_attr(verus_keep_ghost, verus_spec(usable => ensures startup_lease_rule(starts_agent, recovers_worktree, op_id, fence, usable)))]
pub fn startup_lease_is_usable(
    starts_agent: bool,
    recovers_worktree: bool,
    op_id: &str,
    fence: u64,
) -> bool {
    starts_agent && (recovers_worktree || (op_id != "" && fence != 0))
}

// Rule — A failed startup is found only on a failed Agent that keeps the same first prompt and the same budget hold.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures failed_startup_agent_rule(failed, same_receipt, same_hold, found)))]
pub fn agent_failed_startup(failed: bool, same_receipt: bool, same_hold: bool) -> bool {
    failed && same_receipt && same_hold
}

// Rule — A prompt belongs to the startup that is stored with it. Where its receipt is known, the receipt must be the same too.
#[cfg_attr(verus_keep_ghost, verus_spec(belongs => ensures startup_prompt_rule(same_startup, same_receipt, belongs)))]
pub fn prompt_belongs_to_startup(same_startup: bool, same_receipt: Option<bool>) -> bool {
    same_startup
        && match same_receipt {
            Some(same_receipt) => same_receipt,
            None => true,
        }
}

// Rule — A startup failure is recorded when the prompt failed under this fence. Where the stored failure is known, it must be the same too.
#[cfg_attr(verus_keep_ghost, verus_spec(recorded => ensures recorded_failure_rule(failed, stored_fence, fence, same_failure, recorded)))]
pub fn failure_is_recorded(
    failed: bool,
    stored_fence: Option<i64>,
    fence: i64,
    same_failure: Option<bool>,
) -> bool {
    failed
        && match stored_fence {
            Some(stored) => stored == fence,
            None => false,
        }
        && match same_failure {
            Some(same) => same,
            None => true,
        }
}

/// What the stored prompt says before a startup failure is written.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct WaitingPrompt {
    pub pending: bool,
    pub fenced: bool,
    pub queued: bool,
    pub untouched: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FailureStep {
    /// The same failure is already stored.
    Confirm,
    Write,
    Refuse,
}

// Rule — A recorded failure is only confirmed. Otherwise the prompt must still wait for its startup, without a failure fence, a claim or any other work.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures failure_step_rule(recorded, prompt, step)))]
pub fn failure_step(recorded: bool, prompt: WaitingPrompt) -> FailureStep {
    if recorded {
        FailureStep::Confirm
    } else if prompt.pending && !prompt.fenced && prompt.queued && prompt.untouched {
        FailureStep::Write
    } else {
        FailureStep::Refuse
    }
}

/// What the stored prompt and its Agent say when the startup is ready.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReadyPrompt {
    pub pending: bool,
    pub released_at: Option<i64>,
    pub agent_ready: bool,
    pub queued: bool,
    pub leased: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReleaseStep {
    /// The same startup released the prompt before.
    Confirm,
    Write,
    Refuse,
}

// Rule — A waiting prompt is released only for a ready Agent while nobody holds it. One that no longer waits counts as released only under this same fence.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures release_step_rule(prompt, fence, step)))]
pub fn release_step(prompt: ReadyPrompt, fence: i64) -> ReleaseStep {
    if prompt.pending {
        if prompt.agent_ready && prompt.queued && !prompt.leased {
            ReleaseStep::Write
        } else {
            ReleaseStep::Refuse
        }
    } else {
        match prompt.released_at {
            Some(released_at) if released_at == fence => ReleaseStep::Confirm,
            _ => ReleaseStep::Refuse,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HoldCheck {
    /// The prompt never had a budget hold.
    Without,
    /// Compare the stored hold with an unused one.
    Compare,
    Refuse,
}

// Rule — A prompt without a hold must have no budget row, and a hold must name the budget row of this prompt.
#[cfg_attr(verus_keep_ghost, verus_spec(check => ensures startup_hold_rule(hold, stored, key, check)))]
pub fn hold_check(hold: Option<&str>, stored: bool, key: &str) -> HoldCheck {
    match hold {
        None => {
            if stored {
                HoldCheck::Refuse
            } else {
                HoldCheck::Without
            }
        }
        Some(hold) => {
            if stored && hold == key {
                HoldCheck::Compare
            } else {
                HoldCheck::Refuse
            }
        }
    }
}

/// The stored budget hold of a prompt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StoredHold<'a> {
    pub agent: Option<&'a str>,
    pub owner: Option<&'a str>,
    pub turn: bool,
    pub generation: bool,
    pub certification: bool,
    pub valid_policy: bool,
    pub unchanged: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HoldUse {
    /// The hold names this Agent; read the owner of the Agent next.
    ReadOwner,
    Unused,
    Refuse,
}

// Rule — A hold is unused only for the same Agent and the owner of that Agent, without a turn, a runtime generation or a certification, with a valid policy and with an unchanged reservation. The owner is read only for the same Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unused_hold_rule(hold, agent, owner, result)))]
pub fn hold_use(hold: StoredHold<'_>, agent: &str, owner: Option<&str>) -> HoldUse {
    let same_agent = match hold.agent {
        Some(stored) => stored == agent,
        None => false,
    };
    if !same_agent {
        return HoldUse::Refuse;
    }
    let Some(owner) = owner else {
        return HoldUse::ReadOwner;
    };
    let same_owner = match hold.owner {
        Some(stored) => stored == owner,
        None => false,
    };
    let bound = hold.turn || hold.generation || hold.certification;
    if same_owner && !bound && hold.valid_policy && hold.unchanged {
        HoldUse::Unused
    } else {
        HoldUse::Refuse
    }
}
