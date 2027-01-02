//! Select the effects needed to settle a failed numbered Startup.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_failure_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureAuthority {
    Current,
    StaleFence,
    Superseded,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalProofSource<Marker> {
    Purged,
    CheckoutObservedOnPurge(Marker),
    RetainedCheckout(Marker),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalProofWrite<Marker> {
    GuardPurge,
    GuardPurgeAndKeepCheckout(Marker),
    GuardRetainedCheckout(Marker),
    Refuse,
}

// Rule — The actual rollback proof selects the witness that may guard Failed. A purge reservation and retained checkout cannot both authorize it.
#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures startup_terminal_proof_rule(source, purge, checkout, write)))]
pub fn startup_terminal_proof_write<Marker>(
    source: TerminalProofSource<Marker>,
    purge: Option<bool>,
    checkout: Option<bool>,
) -> TerminalProofWrite<Marker> {
    match source {
        TerminalProofSource::Purged if purge == Some(true) && checkout.is_none() => {
            TerminalProofWrite::GuardPurge
        }
        TerminalProofSource::CheckoutObservedOnPurge(marker)
            if purge == Some(true) && checkout.is_none() =>
        {
            TerminalProofWrite::GuardPurgeAndKeepCheckout(marker)
        }
        TerminalProofSource::RetainedCheckout(marker)
            if purge.is_none() && checkout == Some(true) =>
        {
            TerminalProofWrite::GuardRetainedCheckout(marker)
        }
        _ => TerminalProofWrite::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupFailureStep<'a, Row, Bound, Agent, Projection, Event> {
    CheckFence,
    ReadRow,
    BindProof(&'a Row),
    CheckAgent(&'a Bound),
    PinParents(&'a Agent),
    CheckCommand(&'a Agent),
    BuildProjection(&'a Agent),
    GuardWrite(&'a Projection),
    WriteAgent(&'a Projection),
    WriteWorktree(&'a Projection),
    AppendEvent(&'a Projection),
    SettleCommand(&'a Projection),
    EndLease(&'a Projection, &'a Event),
    Answer(FailureAuthority),
}

/// Facts gathered in order inside the failure transaction. Errors stop at their existing I/O boundary.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StartupFailure<'a, Row, Bound, Agent, Projection, Event> {
    pub scope_current: bool,
    pub fence: Option<FailureAuthority>,
    pub row: Option<Option<&'a Row>>,
    pub proof: Option<Option<&'a Bound>>,
    pub agent: Option<Option<&'a Agent>>,
    pub parents_pinned: Option<bool>,
    pub command_checked: bool,
    pub projection: Option<&'a Projection>,
    pub guarded: Option<FailureAuthority>,
    pub agent_written: bool,
    pub worktree_written: bool,
    pub event: Option<&'a Event>,
    pub command_settled: bool,
    pub ended: Option<FailureAuthority>,
}

// Rule — Confirm custody and exact rollback evidence before the guarded write. Then write Agent, Worktree, event and command in order before ending the lease with that event.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures startup_failure_apply_rule(facts, step)))]
pub fn startup_failure_step<'a, Row, Bound, Agent, Projection, Event>(
    facts: &StartupFailure<'a, Row, Bound, Agent, Projection, Event>,
) -> StartupFailureStep<'a, Row, Bound, Agent, Projection, Event> {
    if !facts.scope_current {
        return StartupFailureStep::Answer(FailureAuthority::Superseded);
    }
    match facts.fence {
        None => return StartupFailureStep::CheckFence,
        Some(FailureAuthority::Current) => {}
        Some(answer) => return StartupFailureStep::Answer(answer),
    }
    let row = match facts.row {
        None => return StartupFailureStep::ReadRow,
        Some(None) => return StartupFailureStep::Answer(FailureAuthority::Superseded),
        Some(Some(row)) => row,
    };
    let bound = match facts.proof {
        None => return StartupFailureStep::BindProof(row),
        Some(None) => return StartupFailureStep::Answer(FailureAuthority::Superseded),
        Some(Some(bound)) => bound,
    };
    let agent = match facts.agent {
        None => return StartupFailureStep::CheckAgent(bound),
        Some(None) => return StartupFailureStep::Answer(FailureAuthority::Superseded),
        Some(Some(agent)) => agent,
    };
    match facts.parents_pinned {
        None => return StartupFailureStep::PinParents(agent),
        Some(false) => return StartupFailureStep::Answer(FailureAuthority::Superseded),
        Some(true) => {}
    }
    if !facts.command_checked {
        return StartupFailureStep::CheckCommand(agent);
    }
    let Some(projected) = facts.projection else {
        return StartupFailureStep::BuildProjection(agent);
    };
    match facts.guarded {
        None => return StartupFailureStep::GuardWrite(projected),
        Some(FailureAuthority::Current) => {}
        Some(answer) => return StartupFailureStep::Answer(answer),
    }
    if !facts.agent_written {
        return StartupFailureStep::WriteAgent(projected);
    }
    if !facts.worktree_written {
        return StartupFailureStep::WriteWorktree(projected);
    }
    let Some(event) = facts.event else {
        return StartupFailureStep::AppendEvent(projected);
    };
    if !facts.command_settled {
        return StartupFailureStep::SettleCommand(projected);
    }
    match facts.ended {
        None => StartupFailureStep::EndLease(projected, event),
        Some(answer) => StartupFailureStep::Answer(answer),
    }
}
