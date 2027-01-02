//! Cold create from the runtime image through the provider call.
//!
//! The image, coverage class, journal or plain acknowledgement, and placement
//! are decided here. The provider result is returned as the handle or error
//! the call produced. Inspection, binding, and provider failure classes stay
//! outside this rule. Marker documents stay with the allocation marker rules.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provision_pre_post_rules_spec.rs");

/// The funding error class this caller reduces before it drops the detail.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FundingClass {
    Conflict,
    NotFound,
    RateLimited,
    Retryable,
    NotEnrolled,
    Unfunded,
    Invalid,
}

/// The allocation acknowledgement, or a store failure folded to one retry.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DispatchAnswer {
    Applied,
    Superseded,
    StaleFence,
    StoreError,
}

/// One observation on the way to the provider call.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrePostObservation<'a, H, E> {
    Image(Option<&'a str>),
    Coverage {
        journaled: bool,
        result: Result<Option<u64>, FundingClass>,
    },
    Acknowledgement(DispatchAnswer),
    Placement(bool),
    Provider(Result<H, E>),
}

/// The next effect, or the provider handle or error unchanged.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrePostAction<'a, H, E> {
    Fatal,
    RetryAfterMillis(u64),
    CustodyLost,
    Fund { image: &'a str },
    BeginJournaled { covered: Option<u64> },
    BeginPlain { covered: Option<u64> },
    Place,
    CallProvider,
    Returned(Result<H, E>),
}

/// Rule — Require an image, then fund, acknowledge the journal or plain dispatch, place, and return the provider handle or error unchanged.
#[cfg_attr(
    verus_keep_ghost,
    verus_spec(action => ensures provision_pre_post_result(observed, attempt, action))
)]
pub fn provision_pre_post<'a, H, E>(
    observed: PrePostObservation<'a, H, E>,
    attempt: u32,
) -> PrePostAction<'a, H, E> {
    let delay = if attempt == 0 {
        250
    } else if attempt == 1 {
        500
    } else if attempt == 2 {
        1000
    } else {
        2000
    };
    match observed {
        PrePostObservation::Image(None) => PrePostAction::Fatal,
        PrePostObservation::Image(Some(image)) => PrePostAction::Fund { image },
        PrePostObservation::Coverage {
            result: Err(class), ..
        } => {
            if matches!(
                class,
                FundingClass::Conflict
                    | FundingClass::NotFound
                    | FundingClass::RateLimited
                    | FundingClass::Retryable
            ) {
                PrePostAction::RetryAfterMillis(delay)
            } else {
                PrePostAction::Fatal
            }
        }
        PrePostObservation::Coverage {
            journaled: true,
            result: Ok(covered),
        } => PrePostAction::BeginJournaled { covered },
        PrePostObservation::Coverage {
            journaled: false,
            result: Ok(covered),
        } => PrePostAction::BeginPlain { covered },
        PrePostObservation::Acknowledgement(DispatchAnswer::Applied) => PrePostAction::Place,
        PrePostObservation::Acknowledgement(DispatchAnswer::StaleFence) => {
            PrePostAction::CustodyLost
        }
        PrePostObservation::Acknowledgement(DispatchAnswer::Superseded)
        | PrePostObservation::Acknowledgement(DispatchAnswer::StoreError) => {
            PrePostAction::RetryAfterMillis(delay)
        }
        PrePostObservation::Placement(accepted) => {
            if accepted {
                PrePostAction::CallProvider
            } else {
                PrePostAction::CustodyLost
            }
        }
        PrePostObservation::Provider(result) => PrePostAction::Returned(result),
    }
}
