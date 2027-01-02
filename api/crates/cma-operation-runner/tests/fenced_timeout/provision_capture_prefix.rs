use cma_operation_runner::fenced_timeout::provision_capture_prefix::{
    CapturePrefixAction as Action, CapturePrefixObservation as Observation,
    LegacyCaptureAction as LegacyAction, LegacyCaptureObservation as LegacyObservation,
    ProvisionCaptureProvider as Provider, provision_capture_legacy, provision_capture_prefix,
};
use cma_sandbox_domain::lease::MajorOpKind::{ClaimPreparedSandbox, ProvisionSandbox};

#[test]
fn capture_reads_and_matches_original_detached_checkpoint() {
    let decide = provision_capture_prefix::<u64, u32, u16, u8, u8, &str>;
    let detached = Provider::Detached(7);
    let journal = Provider::Journal(8);

    assert!(matches!(
        decide(Observation::Proof(false)),
        Action::MismatchedProof
    ));
    assert!(matches!(
        decide(Observation::Proof(true)),
        Action::ReadParent
    ));
    assert!(matches!(
        decide(Observation::Parent(
            ProvisionSandbox,
            Err("parent"),
            Some(&detached)
        )),
        Action::Refuse("parent")
    ));
    assert!(matches!(
        decide(Observation::Parent(ProvisionSandbox, Ok(None), None)),
        Action::Pending
    ));
    assert!(matches!(
        decide(Observation::Parent(
            ProvisionSandbox,
            Ok(Some(23)),
            Some(&journal)
        )),
        Action::ReadDetached(23)
    ));
    assert!(matches!(
        decide(Observation::Parent(
            ClaimPreparedSandbox,
            Ok(Some(23)),
            Some(&journal)
        )),
        Action::Captured(23, None)
    ));
    assert!(matches!(
        decide(Observation::Parent(
            ClaimPreparedSandbox,
            Ok(Some(23)),
            Some(&detached)
        )),
        Action::Pending
    ));
    assert!(matches!(
        decide(Observation::Detached(
            23,
            Err("detached"),
            false,
            Some(&journal)
        )),
        Action::Refuse("detached")
    ));
    assert!(matches!(
        decide(Observation::Detached(23, Ok(None), true, Some(&detached))),
        Action::Pending
    ));
    assert!(matches!(
        decide(Observation::Detached(23, Ok(None), true, None)),
        Action::Captured(23, None)
    ));
    assert!(matches!(
        decide(Observation::Detached(23, Ok(Some((34, None))), true, None)),
        Action::Pending
    ));
    assert!(matches!(
        decide(Observation::Detached(
            23,
            Ok(Some((34, Some(45)))),
            true,
            Some(&detached)
        )),
        Action::CheckEngine(23, 34, 45, Some(Provider::Detached(7)))
    ));
    assert!(matches!(
        decide(Observation::Detached(
            23,
            Ok(Some((34, Some(45)))),
            false,
            Some(&journal)
        )),
        Action::CheckLegacy(23, 34, 45, Some(Provider::Journal(8)))
    ));
    assert!(matches!(
        decide(Observation::Qualified(23, 34, 45, false, Some(&detached))),
        Action::Pending
    ));
    assert!(matches!(
        decide(Observation::Qualified(23, 34, 45, true, Some(&journal))),
        Action::Pending
    ));
    assert!(matches!(
        decide(Observation::Qualified(23, 34, 45, true, Some(&detached))),
        Action::CompareDetached(23, 34, 45, &7)
    ));
    assert!(matches!(
        decide(Observation::Qualified(23, 34, 45, true, None)),
        Action::Captured(23, Some((34, 45)))
    ));
    assert!(matches!(
        decide(Observation::Compared(23, 34, 45, false)),
        Action::Pending
    ));
    assert!(matches!(
        decide(Observation::Compared(23, 34, 45, true)),
        Action::Captured(23, Some((34, 45)))
    ));
}

#[test]
fn legacy_capture_checks_revision_claim_and_member_in_order() {
    let origin = "original Claim";
    let seen = std::cell::RefCell::new(Vec::new());
    let decide = |observation| {
        provision_capture_legacy(observation, |recorded: &&str, expected: &&str| {
            seen.borrow_mut().push((*recorded, *expected));
            recorded == expected
        })
    };
    assert!(matches!(
        decide(LegacyObservation::Revision(23, 23)),
        LegacyAction::ReadOrigin
    ));
    assert!(matches!(
        decide(LegacyObservation::Revision(23, 24)),
        LegacyAction::Refused
    ));
    assert!(matches!(
        decide(LegacyObservation::Origin(None)),
        LegacyAction::Refused
    ));
    assert!(matches!(
        decide(LegacyObservation::Origin(Some(&origin))),
        LegacyAction::CompareClaim(&"original Claim")
    ));
    let expected = "claim-uid";
    let changed = "changed-uid";
    for (recorded, expected) in [(None, Some(&expected)), (Some(&expected), None), (None, None)] {
        assert!(matches!(
            decide(LegacyObservation::Claim(&origin, recorded, expected)),
            LegacyAction::Refused
        ));
    }
    assert!(seen.borrow().is_empty());
    assert!(matches!(
        decide(LegacyObservation::Claim(&origin, Some(&changed), Some(&expected))),
        LegacyAction::Refused
    ));
    assert!(matches!(
        decide(LegacyObservation::Claim(&origin, Some(&expected), Some(&expected))),
        LegacyAction::CheckMember(&"original Claim")
    ));
    assert_eq!(*seen.borrow(), [("changed-uid", "claim-uid"), ("claim-uid", "claim-uid")]);
    assert!(matches!(
        decide(LegacyObservation::Member(false)),
        LegacyAction::Refused
    ));
    assert!(matches!(
        decide(LegacyObservation::Member(true)),
        LegacyAction::Accepted
    ));
}
