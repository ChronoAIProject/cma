//! Funded-window recovery after the original parent has been purged.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("provision_missing_funding_rules_spec.rs");

/// Observations from the retained evidence and pending lookup effects.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MissingFundingObservation<Request, Receipt, Error> {
    Evidence(Result<(), (Error, Option<u64>)>),
    CheckedPending(Result<Option<Request>, Error>),
    Lookup {
        request: Request,
        reply: Result<Option<Receipt>, Error>,
        not_found: Error,
    },
}

/// A purged parent can settle a found window or record a failed lookup.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MissingFundingAction<Request, Receipt, Error> {
    CheckPending,
    LookUp(Request),
    SaveRemaining,
    Adopt(Request, Receipt),
    RecordFailure(Error),
    ExtendEvidenceRetry(Error, u64),
    Refuse(Error),
}

/// Rule — Check retained pending only after evidence, adopt the original found receipt, and record absence or failure without reserving again.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_missing_funding_result(observed, action)))]
pub fn provision_missing_funding<Request, Receipt, Error>(
    observed: MissingFundingObservation<Request, Receipt, Error>,
) -> MissingFundingAction<Request, Receipt, Error> {
    use MissingFundingAction as Action;
    use MissingFundingObservation as Observation;
    match observed {
        Observation::Evidence(Ok(())) => Action::CheckPending,
        Observation::CheckedPending(Ok(Some(request))) => Action::LookUp(request),
        Observation::CheckedPending(Ok(None)) => Action::SaveRemaining,
        Observation::Evidence(Err((error, Some(delay)))) => {
            Action::ExtendEvidenceRetry(error, delay)
        }
        Observation::Evidence(Err((error, None))) => return Action::Refuse(error),
        Observation::CheckedPending(Err(error)) => return Action::Refuse(error),
        Observation::Lookup {
            request,
            reply: Ok(Some(receipt)),
            ..
        } => Action::Adopt(request, receipt),
        Observation::Lookup {
            reply: Ok(None),
            not_found,
            ..
        } => Action::RecordFailure(not_found),
        Observation::Lookup {
            reply: Err(error), ..
        } => Action::RecordFailure(error),
    }
}

/// Original identity coordinates stored together in a funding record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct MissingFundingIdentity<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
}

/// The filed quote ID and the identity it qualified.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct MissingFundingQuote<'a> {
    pub quote: &'a str,
    pub identity: MissingFundingIdentity<'a>,
}

/// The actual predecessor retained in current funding.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct MissingFundingPredecessor<'a> {
    pub window: &'a str,
    pub request: &'a str,
    pub identity: MissingFundingIdentity<'a>,
    pub generation: u64,
}

/// The pending record and exact payload at the missing-parent lookup boundary.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MissingFundingPending<'a, Request> {
    pub request: &'a str,
    pub operation: &'a str,
    pub generation: u64,
    pub quote: MissingFundingQuote<'a>,
    pub previous: Option<&'a str>,
    pub payload: Request,
}

/// The record from which the missing-parent recovery reads its authority.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MissingFundingAuthority<'a> {
    pub identity: MissingFundingIdentity<'a>,
    pub generation: u64,
    pub operation: &'a str,
    pub current: Option<MissingFundingPredecessor<'a>>,
    pub quote: Option<MissingFundingQuote<'a>>,
}

/// Rule — Only an exact nonempty pending request with the same retained quote and compatible predecessor can be looked up after the parent is gone.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provision_missing_funding_pending_result(authority, pending, result)))]
pub fn provision_missing_funding_pending<Request>(
    authority: MissingFundingAuthority<'_>,
    pending: Option<MissingFundingPending<'_, Request>>,
) -> Result<Option<Request>, ()> {
    let Some(pending) = pending else {
        return Ok(None);
    };
    let identity = pending.quote.identity;
    if identity.owner != authority.identity.owner
        || identity.sandbox != authority.identity.sandbox
        || pending.generation != authority.generation
        || pending.operation != authority.operation
        || pending.request.is_empty()
        || pending.operation.is_empty()
        || pending.quote.quote.is_empty()
    {
        return Err(());
    }
    match (pending.previous, authority.current) {
        (Some(previous), Some(current))
            if previous == current.window
                && current.identity.owner == authority.identity.owner
                && current.identity.sandbox == authority.identity.sandbox
                && current.generation <= authority.generation
                && current.request != pending.request => {}
        (None, None) => {}
        _ => return Err(()),
    }
    match authority.quote {
        Some(quote)
            if quote.quote == pending.quote.quote
                && quote.identity.owner == authority.identity.owner
                && quote.identity.sandbox == authority.identity.sandbox =>
        {
            Ok(Some(pending.payload))
        }
        _ => Err(()),
    }
}

/// The existing retry paths carry different observations and write different fields.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MissingFundingRetry<Parent, Error> {
    Start(u64),
    Lookup {
        now: u64,
        retry_after: Option<u64>,
        attempts: u32,
    },
    Evidence {
        now: u64,
        retry_after: u64,
        observed_revision: u64,
        durable: Result<Option<(Parent, u64, u64)>, Error>,
    },
}

/// Retry values for the existing write, or the original read refusal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MissingFundingRetryAction<Parent, Error> {
    MarkStopped(u64),
    RecordLookup(Option<u64>, u32),
    ExtendEvidence(Parent, u64),
    Refuse(Error),
    Conflict,
}

#[cfg_attr(verus_keep_ghost, verus_spec(retry_at => ensures retry_at as int == missing_funding_due(now, retry_after)))]
fn capped_retry_due(now: u64, retry_after: u64) -> u64 {
    let delay = if retry_after > 60 { retry_after } else { 60 };
    let cap = i64::MAX as u64;
    let due = now.saturating_add(delay);
    if due < cap {
        due
    } else {
        cap
    }
}

/// Rule — Record only lookup failures as attempts, and extend evidence retry only on the original durable revision.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_missing_funding_retry_result(observed, action)))]
pub fn provision_missing_funding_retry<Parent, Error>(
    observed: MissingFundingRetry<Parent, Error>,
) -> MissingFundingRetryAction<Parent, Error> {
    use MissingFundingRetry as Observation;
    use MissingFundingRetryAction as Action;
    match observed {
        Observation::Start(now) => Action::MarkStopped(now.saturating_add(60)),
        Observation::Lookup {
            now,
            retry_after,
            attempts,
        } => {
            let due = match retry_after {
                Some(delay) => Some(capped_retry_due(now, delay)),
                None => None,
            };
            Action::RecordLookup(due, attempts.saturating_add(1))
        }
        Observation::Evidence {
            durable: Err(error),
            ..
        } => Action::Refuse(error),
        Observation::Evidence {
            now,
            retry_after,
            observed_revision,
            durable: Ok(Some((parent, revision, previous))),
        } if revision == observed_revision => {
            let due = capped_retry_due(now, retry_after);
            Action::ExtendEvidence(parent, if previous > due { previous } else { due })
        }
        Observation::Evidence { .. } => Action::Conflict,
    }
}

/// Rule — Retain the unresolved marker exactly while evidence windows or a pending request remain.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provision_missing_funding_unresolved_result(retained, pending, marker, result)))]
pub fn provision_missing_funding_unresolved<Marker>(
    retained: usize,
    pending: bool,
    marker: Marker,
) -> Option<Marker> {
    if retained != 0 || pending {
        Some(marker)
    } else {
        None
    }
}
