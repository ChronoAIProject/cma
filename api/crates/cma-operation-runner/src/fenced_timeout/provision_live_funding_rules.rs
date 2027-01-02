//! Select the next live funding effect before a Cold provider dispatch.
use super::provision_coverage_quote_rules::{provision_coverage_clock, ClockAction, ClockInput};
use super::provision_funding_identity_rules::provision_funding_owner;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("provision_live_funding_rules_spec.rs");

/// Authority and retry state read from the original billing record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LiveFundingEntry<'a> {
    pub owner: (&'a str, &'a str),
    pub sandbox: (&'a str, &'a str),
    pub generation: u64,
    pub current_generation: u64,
    pub unbilled_generation: Option<u64>,
    pub stopped: bool,
    pub retry_at: u64,
    pub has_last_error: bool,
    pub now: u64,
}

/// The exact quantities already used for the provider quote and reserve request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LiveFundingAllocation {
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub disk_gib: u32,
}

/// The current window coordinates used when deciding whether to extend coverage.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LiveFundingWindow {
    pub generation: u64,
    pub covered_until: u64,
    pub allocation: LiveFundingAllocation,
}

/// Generation custody and the original retained records after pending recovery.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LiveFundingSelection {
    pub generation: u64,
    pub current_generation: u64,
    pub unbilled_generation: Option<u64>,
    pub current: Option<LiveFundingWindow>,
    pub retained_count: usize,
    pub has_quote: bool,
    pub required: LiveFundingAllocation,
    pub now: u64,
}

/// Existing billing answers with the original provider error payload.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LiveFundingQuoteAnswer<Quote, Error> {
    Offered(Quote),
    Refused { error: Error, not_enrolled: bool },
}

/// An observation during the original funding attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LiveFundingObservation<'a, State, Quote, Error> {
    Load(Result<Option<State>, Error>),
    Entry(LiveFundingEntry<'a>),
    Pending(bool),
    Select(LiveFundingSelection),
    Quote {
        reply: LiveFundingQuoteAnswer<Quote, Error>,
        current: bool,
        pending: bool,
        retained: usize,
    },
}

/// The original fund result and the subsequent exact live window.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LiveCoverageObservation<Window, Runtime, Error> {
    Funded(Result<(), Error>),
    AfterFund {
        unbilled_generation: Option<u64>,
        requested_generation: u64,
        current: Option<Window>,
    },
    Live {
        until: u64,
        bound: bool,
        window: Window,
    },
    Runtime(u64, Result<Option<Runtime>, Error>),
    Deadline(u64, Result<(), Error>),
}

/// The next effect before returning a funding cutoff.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LiveCoverageAction<Window, Runtime, Error> {
    RecordFailure(Error),
    ReadWindow,
    ReturnUnbilled,
    MissingWindow,
    SampleClock(Window),
    QualifyRuntime(u64, Window),
    SetDeadline(u64, Runtime),
    Conflict,
    Refuse(Error),
    ReturnCutoff(u64),
}

/// Rule — Record the original fund failure, otherwise sample the clock only for a retained window and require any bound runtime deadline before returning the cutoff.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_live_coverage_result(observed, action)))]
pub fn provision_live_coverage<Window, Runtime, Error>(
    observed: LiveCoverageObservation<Window, Runtime, Error>,
) -> LiveCoverageAction<Window, Runtime, Error> {
    use LiveCoverageAction as Action;
    use LiveCoverageObservation as Observation;
    match observed {
        Observation::Funded(Ok(())) => Action::ReadWindow,
        Observation::Funded(Err(error)) => Action::RecordFailure(error),
        Observation::AfterFund {
            unbilled_generation,
            requested_generation,
            ..
        } if unbilled_generation == Some(requested_generation) => Action::ReturnUnbilled,
        Observation::AfterFund {
            current: Some(window),
            ..
        } => Action::SampleClock(window),
        Observation::AfterFund { current: None, .. } => Action::MissingWindow,
        Observation::Live {
            until,
            bound: true,
            window,
        } => Action::QualifyRuntime(until, window),
        Observation::Live {
            until,
            bound: false,
            ..
        } => Action::ReturnCutoff(until),
        Observation::Runtime(until, Ok(Some(runtime))) => Action::SetDeadline(until, runtime),
        Observation::Runtime(_, Ok(None)) => Action::Conflict,
        Observation::Runtime(_, Err(error)) => Action::Refuse(error),
        Observation::Deadline(_, Err(error)) => Action::Refuse(error),
        Observation::Deadline(until, Ok(())) => Action::ReturnCutoff(until),
    }
}

/// The next effect or refusal of live coverage selection.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LiveFundingAction<State, Quote, Error> {
    CreateState,
    UseState(State),
    Fund,
    ReturnUnbilled,
    RefuseIdentity,
    RefuseStopped,
    RetryScheduled,
    RecoverPending,
    ReadGeneration,
    StartUnbilledGeneration(u64),
    StartReplacementGeneration(u64),
    GenerationOverflow,
    WrongGeneration,
    PriorCoverage,
    InsufficientAllocation,
    ExpiredCoverage,
    Funded,
    EvidenceBacklog,
    GetQuote,
    CommitPending,
    CheckQuote(Quote),
    SaveExclusion,
    Refuse(Error),
}

/// Rule — Use the existing billing record, recover any pending window, then qualify generation, coverage and quote before preparing a reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_live_funding_result(observed, action)))]
pub fn provision_live_funding<State, Quote, Error>(
    observed: LiveFundingObservation<'_, State, Quote, Error>,
) -> LiveFundingAction<State, Quote, Error> {
    use LiveFundingAction as Action;
    use LiveFundingObservation as Observation;
    match observed {
        Observation::Load(Ok(None)) => Action::CreateState,
        Observation::Load(Ok(Some(state))) => Action::UseState(state),
        Observation::Load(Err(error)) => Action::Refuse(error),
        Observation::Entry(entry) => {
            if !provision_funding_owner(entry.owner, entry.sandbox) {
                Action::RefuseIdentity
            } else if entry.unbilled_generation == Some(entry.generation) {
                Action::ReturnUnbilled
            } else if entry.stopped && entry.current_generation == entry.generation {
                Action::RefuseStopped
            } else if entry.retry_at > entry.now && entry.has_last_error {
                Action::RetryScheduled
            } else {
                Action::Fund
            }
        }
        Observation::Pending(true) => Action::RecoverPending,
        Observation::Pending(false) => Action::ReadGeneration,
        Observation::Select(selection) => select_live_funding(selection),
        Observation::Quote {
            reply: LiveFundingQuoteAnswer::Offered(quote),
            ..
        } => Action::CheckQuote(quote),
        Observation::Quote {
            reply:
                LiveFundingQuoteAnswer::Refused {
                    not_enrolled: true, ..
                },
            current: false,
            pending: false,
            retained: 0,
        } => Action::SaveExclusion,
        Observation::Quote {
            reply: LiveFundingQuoteAnswer::Refused { error, .. },
            ..
        } => Action::Refuse(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures live_funding_selection_result(selection, action)))]
fn select_live_funding<State, Quote, Error>(
    selection: LiveFundingSelection,
) -> LiveFundingAction<State, Quote, Error> {
    use LiveFundingAction as Action;
    if selection.unbilled_generation.is_some() {
        return Action::StartUnbilledGeneration(selection.generation);
    }
    if selection.generation != selection.current_generation {
        let Some(next) = selection.current_generation.checked_add(1) else {
            return Action::GenerationOverflow;
        };
        if selection.generation != next {
            return Action::WrongGeneration;
        }
        if (match selection.current {
            Some(window) => window.covered_until > selection.now,
            None => false,
        }) || selection.retained_count != 0
        {
            return Action::PriorCoverage;
        }
        return Action::StartReplacementGeneration(selection.generation);
    }
    if let Some(window) = selection.current {
        if window.generation == selection.generation {
            if selection.required.cpu_millis > window.allocation.cpu_millis
                || selection.required.memory_mib > window.allocation.memory_mib
                || selection.required.disk_gib > window.allocation.disk_gib
            {
                return Action::InsufficientAllocation;
            }
            if window.covered_until <= selection.now {
                return Action::ExpiredCoverage;
            }
            if matches!(
                provision_coverage_clock(ClockInput::Covering {
                    covered_until: window.covered_until,
                    now: selection.now,
                }),
                ClockAction::SampleElapsed,
            ) {
                return Action::Funded;
            }
        }
    }
    if selection.retained_count >= 32 {
        Action::EvidenceBacklog
    } else if !selection.has_quote || selection.current.is_none() {
        Action::GetQuote
    } else {
        Action::CommitPending
    }
}

/// The live funding refusal before deciding whether to save retry state.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LiveFundingFailure<'a, Error> {
    Conflict,
    RateLimited(&'a Error, u64),
    Other(&'a Error),
}

/// Preserve a CAS conflict or write the original failure and next retry.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LiveFundingFailureAction<'a, Error> {
    Skip,
    Save {
        error: &'a Error,
        attempts: u32,
        retry_at: u64,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(wait => ensures wait as int == live_funding_backoff(attempts)))]
fn funding_backoff(attempts: u32) -> u64 {
    match attempts {
        0 => 1,
        1 => 2,
        2 => 4,
        3 => 8,
        4 => 16,
        5 => 32,
        _ => 60,
    }
}

/// Rule — Leave a funding conflict for a fresh authority read. Otherwise record one attempt; use the provider delay for rate limits or the capped exponential delay with the original jitter.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_live_funding_failure_result(failure, attempts, jitter, now, action)))]
pub fn provision_live_funding_failure<Error>(
    failure: LiveFundingFailure<'_, Error>,
    attempts: u32,
    jitter: u64,
    now: u64,
) -> LiveFundingFailureAction<'_, Error> {
    use LiveFundingFailureAction as Action;
    let attempts = attempts.saturating_add(1);
    let (error, delay) = match failure {
        LiveFundingFailure::Conflict => return Action::Skip,
        LiveFundingFailure::RateLimited(error, delay) => (error, delay),
        LiveFundingFailure::Other(error) => {
            (error, funding_backoff(attempts).saturating_add(jitter))
        }
    };
    Action::Save {
        error,
        attempts,
        retry_at: now.saturating_add(delay),
    }
}

/// Rule — Derive a stable retry offset from the original persisted operation bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provision_funding_jitter_result(operation, result)))]
pub fn provision_funding_jitter(operation: &[u8]) -> u64 {
    let mut index = 0;
    let mut offset = 0_u64;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= operation.len(),
        offset < 3,
        offset as int == funding_jitter_prefix(operation@, index as int),
        decreases operation.len() - index,
    ))]
    while index < operation.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal_with_fuel(funding_jitter_prefix, 2);
            assert(funding_jitter_prefix(operation@, index as int + 1)
                == (funding_jitter_prefix(operation@, index as int) + operation@[index as int] as int) % 3);
        }
        offset = (offset + u64::from(operation[index])) % 3;
        index += 1;
    }
    offset
}
