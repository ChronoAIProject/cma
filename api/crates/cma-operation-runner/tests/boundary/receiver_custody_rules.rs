use cma_operation_runner::receiver::{
    ReceiverGrantCustody, ReceiverGrantObservation, TakeoverTarget,
};
use cma_operation_runner::receiver_custody_rules::*;
use cma_runtime_wire::owner_protocol::SandboxOwnerToken;
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

const OWNER: SandboxOwnerToken<'static> = SandboxOwnerToken {
    protocol: 4,
    member: "member",
    epoch: 3,
    sandbox: "sandbox",
    generation: 5,
    boot: "boot",
    home: "home",
};

fn other_owners() -> [SandboxOwnerToken<'static>; 7] {
    [
        SandboxOwnerToken {
            protocol: 3,
            ..OWNER
        },
        SandboxOwnerToken {
            member: "other",
            ..OWNER
        },
        SandboxOwnerToken { epoch: 4, ..OWNER },
        SandboxOwnerToken {
            sandbox: "other",
            ..OWNER
        },
        SandboxOwnerToken {
            generation: 6,
            ..OWNER
        },
        SandboxOwnerToken {
            boot: "other",
            ..OWNER
        },
        SandboxOwnerToken {
            home: "other",
            ..OWNER
        },
    ]
}

fn operation(kind: MajorOpKind, phase: OpExecPhase, source: GrantSource) -> GrantSubject {
    GrantSubject::Operation {
        kind,
        phase,
        generation: 5,
        source,
    }
}

fn grant() -> ReceiverGrantObservation<'static> {
    ReceiverGrantObservation {
        sandbox: "sandbox",
        member: "member",
        epoch: 3,
        fence: 8,
        generation: 5,
        boot: "boot",
        home: "home",
    }
}

#[test]
fn each_source_names_its_own_receiver() {
    let (run, fence) = (OpExecPhase::Executing, OpExecPhase::FencingRollback);
    for (recorded, replacement) in [(true, false), (false, true)] {
        let source = GrantSource::RetainedRuntime {
            recorded,
            replacement,
        };
        for phase in [run, fence] {
            let revive = operation(MajorOpKind::ReviveSandbox, phase, source);
            assert_eq!(grant_subject_named(5, revive), replacement);
            assert!(!grant_subject_named(4, revive));
            let pause = operation(MajorOpKind::PauseSandbox, phase, source);
            assert_eq!(grant_subject_named(5, pause), recorded);
            assert_eq!(grant_subject_named(4, pause), recorded);
        }
        let active = GrantSubject::Active {
            committed: recorded,
        };
        assert_eq!(grant_subject_named(5, active), recorded);
    }
    for (phase, accepted) in [(run, [1, 2, 3, 4, 5]), (fence, [1, 2, 3, 4, 6])] {
        let create = operation(
            MajorOpKind::ProvisionSandbox,
            phase,
            GrantSource::Allocation,
        );
        let update = operation(
            MajorOpKind::UpdateSandboxImage,
            phase,
            GrantSource::Allocation,
        );
        let slot = operation(MajorOpKind::StartAgent, phase, GrantSource::AgentSlot);
        for observed in 0..8 {
            assert_eq!(grant_subject_named(observed, create), observed == 5);
            assert_eq!(
                grant_subject_named(observed, update),
                accepted.contains(&observed),
                "{phase:?} {observed}"
            );
            assert!(!grant_subject_named(observed, slot));
        }
    }
}

#[test]
fn a_grant_needs_its_owner_and_its_receiver() {
    let custody = || ReceiverGrantCustody::Operation {
        member: "member",
        epoch: 3,
        fence: 8,
    };
    let named = GrantSubject::Active { committed: true };
    let other = GrantSubject::Active { committed: false };
    assert!(custody_grant_matches("sandbox", custody(), grant(), named));
    assert!(!custody_grant_matches("sandbox", custody(), grant(), other));
    assert!(!custody_grant_matches("other", custody(), grant(), named));
    for (observed_epoch, matches) in [(2, true), (3, true), (4, false)] {
        let active = ReceiverGrantCustody::Active { observed_epoch };
        assert_eq!(
            custody_grant_matches("sandbox", active, grant(), named),
            matches
        );
    }
}

#[test]
fn one_changed_field_is_another_owner() {
    assert!(same_owner(OWNER, OWNER));
    let observed = (OWNER, "handle");
    assert!(same_receiver(Some(observed), observed));
    assert!(!same_receiver(Some((OWNER, "other")), observed));
    assert!(!same_receiver(None, observed));
    for other in other_owners() {
        assert!(!same_owner(OWNER, other), "{other:?}");
        assert!(!same_owner(other, OWNER), "{other:?}");
        assert!(
            !same_receiver(Some((other, "handle")), observed),
            "{other:?}"
        );
    }
}

#[test]
fn a_pinned_receiver_keeps_owner_handle_and_placement() {
    let admitted =
        |owner, handle, placed| pinned_renewal_admitted(OWNER, owner, handle, "handle", placed);
    assert!(admitted(OWNER, "handle", true));
    assert!(!admitted(OWNER, "handle", false));
    assert!(!admitted(OWNER, "other", true));
    for other in other_owners() {
        assert!(!admitted(other, "handle", true), "{other:?}");
    }
}

#[test]
fn an_operation_receiver_needs_scope_owner_and_handle() {
    for in_scope in [false, true] {
        for valid_owner in [false, true] {
            for handle in ["", "handle"] {
                assert_eq!(
                    operation_renewal_admitted(in_scope, valid_owner, handle),
                    in_scope && valid_owner && handle == "handle"
                );
            }
        }
    }
}

#[test]
fn a_first_confirmation_needs_its_own_matching_grant() {
    for claim_present in [false, true] {
        for controller_present in [false, true] {
            assert_eq!(
                unclaimed_allocation(TakeoverTarget::Allocation {
                    claim_present,
                    controller_present,
                }),
                !claim_present && !controller_present
            );
            assert_eq!(
                challenge_covered(claim_present, controller_present),
                !claim_present || controller_present
            );
        }
    }
    assert!(!unclaimed_allocation(TakeoverTarget::RetainedRuntime));
    assert!(!unclaimed_allocation(TakeoverTarget::AgentSlot));
    assert!(confirmable_grant("member", "member", true));
    assert!(!confirmable_grant("member", "other", true));
    assert!(!confirmable_grant("member", "member", false));
}

#[test]
fn a_renewal_starts_only_from_a_living_grant() {
    assert!(pinned_renewal_starts(1, "member", "member", true));
    assert!(!pinned_renewal_starts(0, "member", "member", true));
    assert!(!pinned_renewal_starts(1, "member", "other", true));
    assert!(!pinned_renewal_starts(1, "member", "member", false));
}

#[test]
fn a_wrong_lease_period_is_a_conflict_before_the_rest() {
    use PinnedChallenge::{Confirm, Conflict, Stop};
    assert_eq!(pinned_challenge(true, OWNER, OWNER, "nonce", true), Confirm);
    assert_eq!(pinned_challenge(true, OWNER, OWNER, "nonce", false), Stop);
    assert_eq!(pinned_challenge(true, OWNER, OWNER, "", true), Stop);
    assert_eq!(
        pinned_challenge(false, OWNER, OWNER, "nonce", true),
        Conflict
    );
    for other in other_owners() {
        assert_eq!(pinned_challenge(true, OWNER, other, "nonce", true), Stop);
        assert_eq!(pinned_challenge(false, OWNER, other, "", false), Conflict);
    }
}

#[test]
fn late_revive_times_follow_the_server_clock() {
    assert_eq!(bounded_time(i128::MAX), i64::MAX);
    assert_eq!(bounded_time(i128::MIN), i64::MIN);
    assert_eq!(bounded_time(-7), -7);
    for (server, elapsed, deadline, lease) in [
        (1_000, 200_u128, 1_500, 1_300),
        (1_000, 400, 1_500, 1_300),
        (i64::MAX, 1, 0, i64::MIN),
        (i64::MIN, u128::MAX, i64::MAX, 0),
        (0, 0, i64::MIN, i64::MAX),
    ] {
        let clock = server.saturating_add(i64::try_from(elapsed).unwrap_or(i64::MAX));
        for placement in [0, 90, u128::MAX] {
            assert_eq!(
                late_revive_times(server, elapsed, deadline, lease, placement),
                LateReviveTimes {
                    hard: deadline.saturating_sub(clock),
                    operation: lease.saturating_sub(clock),
                    placement: i64::try_from(placement).unwrap_or(i64::MAX),
                }
            );
        }
    }
}

#[test]
fn one_receipt_keeps_its_clock_and_bounds_its_time() {
    assert_eq!(kept_clock(Some(7)), ServerClock::Keep(7));
    assert_eq!(
        (renewal_due_at(Some(7), 9), renewal_due_at(None, 9)),
        (7, 9)
    );
    assert_eq!(kept_clock::<u8>(None), ServerClock::Read);
    for remaining in [
        0,
        90,
        u128::from(u64::MAX),
        u128::from(u64::MAX) + 1,
        u128::MAX,
    ] {
        assert_eq!(
            carried_remaining(remaining),
            u64::try_from(remaining).unwrap_or(u64::MAX)
        );
    }
}

#[test]
fn a_late_revive_needs_row_operation_and_placement() {
    for stored in [false, true] {
        for renews in [false, true] {
            assert_eq!(
                late_revive_current(stored, renews, Some(7)),
                (stored && renews).then_some(7)
            );
            assert_eq!(late_revive_current::<u8>(stored, renews, None), None);
        }
    }
}
