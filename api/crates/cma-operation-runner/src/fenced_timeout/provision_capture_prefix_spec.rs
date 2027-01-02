verus! {

pub open spec fn capture_provider_requires_detached<Proved, Journal>(
    provider: Option<&ProvisionCaptureProvider<Proved, Journal>>,
) -> bool {
    provider matches Some(value) && *value is Detached
}

pub open spec fn provision_capture_prefix_result<P, D, C, Q, J, E>(
    observed: CapturePrefixObservation<'_, P, D, C, Q, J, E>,
    action: CapturePrefixAction<'_, P, D, C, Q, J, E>,
) -> bool {
    match observed {
        CapturePrefixObservation::Proof(matches_proof) =>
            (matches_proof && action is ReadParent) || (!matches_proof && action is MismatchedProof),
        CapturePrefixObservation::Parent(kind, result, provider) => match result {
            Err(error) => action matches CapturePrefixAction::Refuse(actual) && actual == error,
            Ok(None) => action is Pending,
            Ok(Some(parent)) => if kind is ProvisionSandbox {
                action matches CapturePrefixAction::ReadDetached(actual) && actual == parent
            } else if capture_provider_requires_detached(provider) {
                action is Pending
            } else {
                action matches CapturePrefixAction::Captured(actual, None) && actual == parent
            },
        },
        CapturePrefixObservation::Detached(parent, result, engine, provider) => match result {
            Err(error) => action matches CapturePrefixAction::Refuse(actual) && actual == error,
            Ok(None) => if capture_provider_requires_detached(provider) {
                action is Pending
            } else {
                action matches CapturePrefixAction::Captured(actual, None) && actual == parent
            },
            Ok(Some((_, None))) => action is Pending,
            Ok(Some((detached, Some(cleanup)))) => if engine {
                action matches CapturePrefixAction::CheckEngine(p, d, c, q)
                    && (p, d, c, q) == (parent, detached, cleanup, provider)
            } else {
                action matches CapturePrefixAction::CheckLegacy(p, d, c, q)
                    && (p, d, c, q) == (parent, detached, cleanup, provider)
            },
        },
        CapturePrefixObservation::Qualified(parent, detached, cleanup, qualified, provider) =>
            if !qualified {
                action is Pending
            } else {
                match provider {
                    Some(value) => match *value {
                        ProvisionCaptureProvider::Detached(proved) =>
                            action matches CapturePrefixAction::CompareDetached(p, d, c, q)
                                && (p, d, c, *q) == (parent, detached, cleanup, proved),
                        ProvisionCaptureProvider::Journal(_) => action is Pending,
                    },
                    None => action matches CapturePrefixAction::Captured(p, Some((d, c)))
                        && (p, d, c) == (parent, detached, cleanup),
                }
            },
        CapturePrefixObservation::Compared(parent, detached, cleanup, exact) => if exact {
            action matches CapturePrefixAction::Captured(p, Some((d, c)))
                && (p, d, c) == (parent, detached, cleanup)
        } else {
            action is Pending
        },
    }
}

#[verifier::prophetic]
pub open spec fn provision_capture_claim_answer<'a, Origin, Claim, F: FnOnce(&'a Claim, &'a Claim) -> bool>(
    observed: LegacyCaptureObservation<'a, Origin, Claim>,
    same_claim: F,
) -> bool {
    match observed {
        LegacyCaptureObservation::Claim(_, Some(recorded), Some(expected)) => {
            &&& same_claim.requires((recorded, expected))
            &&& (same_claim.ensures((recorded, expected), true) || same_claim.ensures((recorded, expected), false))
            &&& !(same_claim.ensures((recorded, expected), true) && same_claim.ensures((recorded, expected), false))
        },
        _ => !(observed matches LegacyCaptureObservation::Claim(_, Some(_), Some(_))),
    }
}

#[verifier::prophetic]
pub open spec fn provision_capture_legacy_result<'a, Origin, Claim, F: FnOnce(&'a Claim, &'a Claim) -> bool>(
    observed: LegacyCaptureObservation<'a, Origin, Claim>,
    same_claim: F,
    action: LegacyCaptureAction<'a, Origin>,
) -> bool {
    match observed {
        LegacyCaptureObservation::Revision(expected, found) =>
            (expected == found && action is ReadOrigin) || (expected != found && action is Refused),
        LegacyCaptureObservation::Origin(Some(origin)) =>
            action matches LegacyCaptureAction::CompareClaim(actual) && *actual == *origin,
        LegacyCaptureObservation::Origin(None) => action is Refused,
        LegacyCaptureObservation::Claim(origin, Some(recorded), Some(expected)) => if
            same_claim.ensures((recorded, expected), true)
        {
            action matches LegacyCaptureAction::CheckMember(actual) && *actual == *origin
        } else {
            action is Refused
        },
        LegacyCaptureObservation::Claim(_, _, _) => action is Refused,
        LegacyCaptureObservation::Member(matches_member) =>
            (matches_member && action is Accepted) || (!matches_member && action is Refused),
    }
}

}
