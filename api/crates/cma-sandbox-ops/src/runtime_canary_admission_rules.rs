//! Classify the original runtime canary admission results.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_canary_admission_rules_spec.rs");

// Rule — The existing canary write failure selects its original public disposition.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_canary_write_refusal_rule(failure, result)))]
pub fn runtime_canary_write_refusal(failure: RuntimeCanaryWriteFailure) -> RuntimeCanaryRefusal {
    use RuntimeCanaryRefusal as Refusal;
    use RuntimeCanaryWriteFailure as Failure;
    match failure {
        Failure::Closed => Refusal::Closed,
        Failure::Refused => Refusal::Conflict,
        Failure::OwnerUnavailable => Refusal::Forbidden,
        Failure::Store | Failure::Driver | Failure::Unresolved => Refusal::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeCanaryWriteFailure {
    Closed,
    Refused,
    OwnerUnavailable,
    Store,
    Driver,
    Unresolved,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeCanaryRefusal {
    Closed,
    Conflict,
    Forbidden,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeCanaryRedemption<'a> {
    Created(&'a str),
    Retained(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeCanaryDispatch<'a> {
    Schedule(&'a str),
    ResumeThenSchedule(&'a str),
}

// Rule — Newly created operations schedule immediately. A retained redemption
// resumes the exact recorded operation before it schedules.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_canary_dispatch_rule(redemption, result)))]
pub fn runtime_canary_dispatch(
    redemption: RuntimeCanaryRedemption<'_>,
) -> RuntimeCanaryDispatch<'_> {
    match redemption {
        RuntimeCanaryRedemption::Created(id) => RuntimeCanaryDispatch::Schedule(id),
        RuntimeCanaryRedemption::Retained(id) => RuntimeCanaryDispatch::ResumeThenSchedule(id),
    }
}

// Rule — Fresh admission requires enabled writes and the exact configured owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_canary_owner_rule(enabled, owners, owner, result)))]
pub fn runtime_canary_owner(enabled: bool, owners: &[&str], owner: &str) -> bool {
    enabled && crate::outbox_debt_write_rules::debt_lease_text(owners, owner)
}

// Rule — Return the first original position with the exact requested release key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_canary_release_index_rule(keys, requested, result)))]
pub fn runtime_canary_release_index(keys: &[&str], requested: &str) -> Option<usize> {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        i <= keys.len(),
        forall|j: int| 0 <= j < i ==> (#[trigger] keys@[j])@ != requested@,
        decreases keys.len() - i,
    ))]
    while i < keys.len() {
        if keys[i] == requested {
            return Some(i);
        }
        i += 1;
    }
    None
}

// Rule — Return a release for an admitted owner with a matching catalog entry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_canary_release_rule(enabled, owners, owner, keys, requested, result)))]
pub fn runtime_canary_release(
    enabled: bool,
    owners: &[&str],
    owner: &str,
    keys: &[&str],
    requested: &str,
) -> Option<usize> {
    if runtime_canary_owner(enabled, owners, owner) {
        runtime_canary_release_index(keys, requested)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeCanaryLane {
    Agent,
    DebianDesktop,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeCanaryDesktop {
    Unobserved,
    NoProvider,
    Available,
    Unsupported,
    TemporarilyUnavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeCanaryFresh {
    Refused,
    ProbeDesktop,
    Admitted,
}

// Rule — Agent canaries proceed without a probe. Debian Desktop needs an
// available capability from the original release before fresh redemption.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_canary_fresh_rule(lane, desktop, result)))]
pub fn runtime_canary_fresh(
    lane: RuntimeCanaryLane,
    desktop: RuntimeCanaryDesktop,
) -> RuntimeCanaryFresh {
    use RuntimeCanaryDesktop as Desktop;
    use RuntimeCanaryFresh as Fresh;
    match (lane, desktop) {
        (RuntimeCanaryLane::Agent, _) | (_, Desktop::Available) => Fresh::Admitted,
        (_, Desktop::Unobserved) => Fresh::ProbeDesktop,
        (_, Desktop::NoProvider | Desktop::Unsupported | Desktop::TemporarilyUnavailable) => {
            Fresh::Refused
        }
    }
}

// Rule — A closed task queue refuses redemption before the original readiness read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_canary_redemption_open_rule(tasks_closed, result)))]
pub fn runtime_canary_redemption_open(tasks_closed: bool) -> bool {
    !tasks_closed
}
