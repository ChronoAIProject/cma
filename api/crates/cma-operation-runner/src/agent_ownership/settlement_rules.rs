//! Decide how a retired owner and its receivers are settled.

use super::Settlement;
use crate::ownership::{receiver_registration_action, ReceiverRegistration};
use cma_sandbox_contract::owner_protocol::{ReceiverCleanup, ReceiverConfirmationCustody};
use cma_sandbox_domain::ownership::OwnershipError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("settlement_rules_spec.rs");

/// What a read of the successor allows.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SuccessorRead {
    Finish(Settlement),
    FallBack,
    Refuse(OwnershipError),
}

/// Which deadline ends the renewal of a challenged owner.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChallengeEnd {
    Caller,
    Owner,
}

/// Which store call renews a challenged owner.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChallengePath<Write> {
    Retained(Write),
    Owned,
    Issued(Write),
    Direct,
}

/// What the lookup of a stopped runtime allows.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoppedReceiver<Cleanup, Failure> {
    AskLive,
    Settled(Cleanup),
    Failed(Failure),
}

/// Rule — The successor is read after an unfinished attempt, during a drain, or once a receiver has failed for good.
#[cfg_attr(verus_keep_ghost, verus_spec(due => ensures due_successor_read_result(unfinished, draining, receiver_failed, due)))]
pub fn successor_read_is_due(unfinished: bool, draining: bool, receiver_failed: bool) -> bool {
    unfinished || draining || receiver_failed
}

/// Rule — Only a proven successor with an ended renewal finishes without the receivers. No proof or no answer falls back to them, and every other error is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures successor_read_result(read, end)))]
pub fn successor_read_end(
    read: Result<(Option<Settlement>, bool), OwnershipError>,
) -> SuccessorRead {
    match read {
        Ok((Some(settlement), true)) => SuccessorRead::Finish(settlement),
        Ok(_) => SuccessorRead::FallBack,
        Err(OwnershipError::Unavailable(_)) => SuccessorRead::FallBack,
        Err(error) => SuccessorRead::Refuse(error),
    }
}

/// Rule — A recorded receiver failure bars the release of the owner.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures release_admission_result(receiver_failure, admitted)))]
pub fn release_admission(receiver_failure: Option<OwnershipError>) -> Result<(), OwnershipError> {
    match receiver_failure {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// Rule — Only a confirmed release of a cancelled receiver wakes the member, and only while it serves.
#[cfg_attr(verus_keep_ghost, verus_spec(due => ensures due_recovery_wake_result(settlement, receiver_cancelled, serving, due)))]
pub fn recovery_wake_is_due(
    settlement: Settlement,
    receiver_cancelled: bool,
    serving: bool,
) -> bool {
    match settlement {
        Settlement::Released => receiver_cancelled && serving,
        Settlement::Superseded { .. } => false,
    }
}

/// Rule — A receiver registers only with a current owner. Then the capacity limits new identities, and only a receiver that was never told may be replaced.
#[cfg_attr(verus_keep_ghost, verus_spec(registration => ensures current_registration_result(current, confirmation, count, limit, registration)))]
pub fn receiver_registration(
    current: bool,
    confirmation: Option<ReceiverConfirmationCustody>,
    count: usize,
    limit: usize,
) -> ReceiverRegistration {
    if current {
        receiver_registration_action(confirmation, count, limit)
    } else {
        ReceiverRegistration::Refuse
    }
}

/// Rule — A challenged owner renews only with a store and before both deadlines. The earlier deadline ends it.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures challenge_end_result(caller_ns, owner_ns, stored, end)))]
pub fn challenge_end(
    caller_ns: i128,
    owner_ns: Option<i128>,
    stored: bool,
) -> Option<ChallengeEnd> {
    match owner_ns {
        Some(owner_ns) if stored && caller_ns > 0 && owner_ns > 0 => {
            if owner_ns < caller_ns {
                Some(ChallengeEnd::Owner)
            } else {
                Some(ChallengeEnd::Caller)
            }
        }
        _ => None,
    }
}

/// Rule — A prepared write is used if the store offers one. The policy decides whether the owner retains its outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(path => ensures challenge_path_result(contained, write, path)))]
pub fn challenge_path<Write>(contained: bool, write: Option<Write>) -> ChallengePath<Write> {
    match write {
        Some(write) => {
            if contained {
                ChallengePath::Retained(write)
            } else {
                ChallengePath::Issued(write)
            }
        }
        None => {
            if contained {
                ChallengePath::Owned
            } else {
                ChallengePath::Direct
            }
        }
    }
}

/// Rule — A renewal reply counts only strictly before its deadline and only for an owner that is still current.
#[cfg_attr(verus_keep_ghost, verus_spec(timely => ensures timely_challenge_result(remaining_ns, current, timely)))]
pub fn challenge_reply_is_timely(remaining_ns: i128, current: bool) -> bool {
    remaining_ns > 0 && current
}

/// Rule — A proof of a stopped runtime settles its receiver. Only a missing proof asks the running one, and a failed lookup stays a failure.
#[cfg_attr(verus_keep_ghost, verus_spec(receiver => ensures stopped_receiver_result(lookup, receiver)))]
pub fn stopped_receiver<Cleanup, Failure>(
    lookup: Result<Option<Cleanup>, Failure>,
) -> StoppedReceiver<Cleanup, Failure> {
    match lookup {
        Ok(None) => StoppedReceiver::AskLive,
        Ok(Some(cleanup)) => StoppedReceiver::Settled(cleanup),
        Err(failure) => StoppedReceiver::Failed(failure),
    }
}

/// Rule — A receiver leaves the registry for every confirmed cleanup, but not because no receiver was found.
#[cfg_attr(verus_keep_ghost, verus_spec(leaves => ensures leaving_receiver_result(cleanup, leaves)))]
pub fn receiver_leaves_registry(cleanup: ReceiverCleanup) -> bool {
    match cleanup {
        ReceiverCleanup::Acknowledged => true,
        ReceiverCleanup::StoppedAfterPause => true,
        ReceiverCleanup::StoppedBeforeRevive => true,
        ReceiverCleanup::StoppedBeforeImageUpdate => true,
        ReceiverCleanup::StoppedAfterRetirement => true,
        ReceiverCleanup::NoReceiver => false,
    }
}

/// Rule — The first error of several receivers is the one that is reported.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures first_error_result(first, next, kept)))]
pub fn first_error_of<E>(first: Option<E>, next: E) -> E {
    match first {
        Some(first) => first,
        None => next,
    }
}

/// Rule — The first receiver in identity order that failed for good is reported with its own failure. A receiver without an end never hides it.
#[cfg_attr(verus_keep_ghost, verus_spec(first => ensures first_terminal_result(receivers, first)))]
pub fn first_terminal_receiver<'a, Failure: Copy>(
    receivers: &[(&'a str, Option<Failure>)],
) -> Option<(&'a str, Failure)> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= receivers.len(), forall|i: int| 0 <= i < index ==> (#[trigger] receivers@[i]).1 is None,
        decreases receivers.len() - index,
    ))]
    while index < receivers.len() {
        let (identity, terminal) = receivers[index];
        if let Some(failure) = terminal {
            return Some((identity, failure));
        }
        index += 1;
    }
    None
}
