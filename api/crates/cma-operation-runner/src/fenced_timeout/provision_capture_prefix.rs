//! Ordered rollback capture reads before the dispatched Home is considered.

use cma_sandbox_domain::lease::MajorOpKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("provision_capture_prefix_spec.rs");

/// The original evidence supplied by a completed provider fence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionCaptureProvider<Detached, Journal> {
    Detached(Detached),
    Journal(Journal),
}

/// Results of the reads and checks performed before Home inventory.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CapturePrefixObservation<'a, Parent, Detached, Cleanup, Proved, Journal, Error> {
    Proof(bool),
    Parent(
        MajorOpKind,
        Result<Option<Parent>, Error>,
        Option<&'a ProvisionCaptureProvider<Proved, Journal>>,
    ),
    Detached(
        Parent,
        Result<Option<(Detached, Option<Cleanup>)>, Error>,
        bool,
        Option<&'a ProvisionCaptureProvider<Proved, Journal>>,
    ),
    Qualified(
        Parent,
        Detached,
        Cleanup,
        bool,
        Option<&'a ProvisionCaptureProvider<Proved, Journal>>,
    ),
    Compared(Parent, Detached, Cleanup, bool),
}

/// The next read, check, or original values for the rest of capture.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CapturePrefixAction<'a, Parent, Detached, Cleanup, Proved, Journal, Error> {
    MismatchedProof,
    ReadParent,
    ReadDetached(Parent),
    CheckEngine(
        Parent,
        Detached,
        Cleanup,
        Option<&'a ProvisionCaptureProvider<Proved, Journal>>,
    ),
    CheckLegacy(
        Parent,
        Detached,
        Cleanup,
        Option<&'a ProvisionCaptureProvider<Proved, Journal>>,
    ),
    CompareDetached(Parent, Detached, Cleanup, &'a Proved),
    Captured(Parent, Option<(Detached, Cleanup)>),
    Pending,
    Refuse(Error),
}

/// Rule — Read the parent only with matching proof, qualify any Cold detached Home, and retain it only with the exact provider evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_capture_prefix_result(observed, action)))]
pub fn provision_capture_prefix<Parent, Detached, Cleanup, Proved, Journal, Error>(
    observed: CapturePrefixObservation<'_, Parent, Detached, Cleanup, Proved, Journal, Error>,
) -> CapturePrefixAction<'_, Parent, Detached, Cleanup, Proved, Journal, Error> {
    use CapturePrefixAction as Action;
    use CapturePrefixObservation as Observation;
    use ProvisionCaptureProvider as Provider;

    match observed {
        Observation::Proof(false) => Action::MismatchedProof,
        Observation::Proof(true) => Action::ReadParent,
        Observation::Parent(_, Err(error), _) | Observation::Detached(_, Err(error), _, _) => {
            Action::Refuse(error)
        }
        Observation::Parent(_, Ok(None), _) => Action::Pending,
        Observation::Parent(MajorOpKind::ProvisionSandbox, Ok(Some(parent)), _) => {
            Action::ReadDetached(parent)
        }
        Observation::Parent(_, Ok(Some(parent)), provider)
        | Observation::Detached(parent, Ok(None), _, provider) => match provider {
            Some(Provider::Detached(_)) => Action::Pending,
            Some(Provider::Journal(_)) | None => Action::Captured(parent, None),
        },
        Observation::Detached(_, Ok(Some((_, None))), _, _) => Action::Pending,
        Observation::Detached(parent, Ok(Some((detached, Some(cleanup)))), engine, provider) => {
            if engine {
                Action::CheckEngine(parent, detached, cleanup, provider)
            } else {
                Action::CheckLegacy(parent, detached, cleanup, provider)
            }
        }
        Observation::Qualified(parent, detached, cleanup, true, provider) => match provider {
            Some(Provider::Detached(proved)) => {
                Action::CompareDetached(parent, detached, cleanup, proved)
            }
            Some(Provider::Journal(_)) => Action::Pending,
            None => Action::Captured(parent, Some((detached, cleanup))),
        },
        Observation::Compared(parent, detached, cleanup, true) => {
            Action::Captured(parent, Some((detached, cleanup)))
        }
        Observation::Qualified(_, _, _, false, _) | Observation::Compared(_, _, _, false) => {
            Action::Pending
        }
    }
}

/// Original legacy observations, taken in the same order as the stored claim comparison.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LegacyCaptureObservation<'a, Origin, Claim> {
    Revision(u64, u64),
    Origin(Option<&'a Origin>),
    Claim(&'a Origin, Option<&'a Claim>, Option<&'a Claim>),
    Member(bool),
}

/// Next legacy check, carrying the exact receipt authority where needed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LegacyCaptureAction<'a, Origin> {
    ReadOrigin,
    CompareClaim(&'a Origin),
    CheckMember(&'a Origin),
    Accepted,
    Refused,
}

/// Rule — Require the original revision, receipt authority, Claim and member in order.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    requires provision_capture_claim_answer(observed, same_claim),
    ensures provision_capture_legacy_result(observed, same_claim, action),
))]
pub fn provision_capture_legacy<'a, Origin, Claim, F: FnOnce(&'a Claim, &'a Claim) -> bool>(
    observed: LegacyCaptureObservation<'a, Origin, Claim>,
    same_claim: F,
) -> LegacyCaptureAction<'a, Origin> {
    use LegacyCaptureAction as Action;
    use LegacyCaptureObservation as Observation;

    match observed {
        Observation::Revision(expected, found) if expected == found => Action::ReadOrigin,
        Observation::Origin(Some(origin)) => Action::CompareClaim(origin),
        Observation::Claim(origin, Some(recorded), Some(expected)) => {
            if same_claim(recorded, expected) {
                Action::CheckMember(origin)
            } else {
                Action::Refused
            }
        }
        Observation::Member(true) => Action::Accepted,
        Observation::Revision(_, _)
        | Observation::Origin(None)
        | Observation::Claim(_, _, _)
        | Observation::Member(false) => Action::Refused,
    }
}
