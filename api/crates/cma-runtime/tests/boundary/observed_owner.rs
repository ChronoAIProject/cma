use cma_runtime::decisions::Revocation;
use cma_runtime::observed_owner::*;

fn agent() -> ObservedOwner<'static> {
    ObservedOwner {
        protocol: 1, member: "manager", epoch: 7, identity: OwnerIdentity::Agent { agent: "agent" },
    }
}

#[test]
fn every_observed_session_can_refuse_the_effect() {
    for (observed, superseded) in [
        (&[][..], false),
        (&[true][..], true),
        (&[false][..], false),
        (&[false, false, false][..], false),
        (&[true, false, false][..], true),
        (&[false, false, true][..], true),
    ] {
        assert_eq!(
            any_observed_session_superseded(observed, |_, state| *state),
            superseded
        );
    }

    let mut reads = 0;
    assert!(any_observed_session_superseded(
        &[false, true, false],
        |position, state| {
            assert_eq!(position, reads);
            reads += 1;
            *state
        }
    ));
    assert_eq!(reads, 2);
}

fn sandbox() -> ObservedOwner<'static> {
    ObservedOwner {
        protocol: 1, member: "manager", epoch: 7,
        identity: OwnerIdentity::Sandbox { sandbox: "sandbox", generation: 9, home: "home", boot: "boot" },
    }
}

#[test]
fn exact_owner_covers_every_agent_and_sandbox_field() {
    let agent = agent();
    let sandbox = sandbox();
    assert!(same_owner(agent, agent));
    assert!(same_owner(sandbox, sandbox));
    for other in [
        ObservedOwner { protocol: 2, ..agent },
        ObservedOwner { member: "other", ..agent },
        ObservedOwner { epoch: 8, ..agent },
        ObservedOwner { identity: OwnerIdentity::Agent { agent: "other" }, ..agent },
        sandbox,
    ] {
        assert!(!same_owner(agent, other));
    }
    for identity in [
        OwnerIdentity::Sandbox { sandbox: "other", generation: 9, home: "home", boot: "boot" },
        OwnerIdentity::Sandbox { sandbox: "sandbox", generation: 8, home: "home", boot: "boot" },
        OwnerIdentity::Sandbox { sandbox: "sandbox", generation: 9, home: "other", boot: "boot" },
        OwnerIdentity::Sandbox { sandbox: "sandbox", generation: 9, home: "home", boot: "other" },
    ] {
        assert!(!same_owner(sandbox, ObservedOwner { identity, ..sandbox }));
    }
}

#[test]
fn full_owner_admission_distinguishes_renewal_replacement_and_retirement() {
    let current = agent();
    assert!(observed_owner_admissible(None, current, true));
    assert!(observed_owner_admissible(Some(current), current, false));
    assert!(!observed_owner_admissible(Some(current), current, true));
    assert!(!observed_owner_admissible(Some(current), sandbox(), false));
    assert!(observed_owner_admissible(Some(current), ObservedOwner { epoch: 8, ..sandbox() }, true));
}

#[test]
fn full_owner_revocation_refuses_another_member_at_the_same_epoch() {
    let current = agent();
    assert_eq!(observed_owner_revocation(None, current), Revocation::Record);
    assert_eq!(observed_owner_revocation(Some(current), current), Revocation::Record);
    assert_eq!(observed_owner_revocation(Some(current), ObservedOwner { epoch: 6, ..current }), Revocation::IgnoreObsolete);
    assert_eq!(observed_owner_revocation(Some(current), ObservedOwner { member: "other", ..current }), Revocation::RefuseConflictingOwner);
    assert_eq!(observed_owner_revocation(Some(current), sandbox()), Revocation::RefuseConflictingOwner);
}

#[test]
fn full_owner_supersession_keeps_exact_live_renewals() {
    let current = agent();
    assert!(!observed_owner_supersedes(None, Some(current), true));
    assert!(observed_owner_supersedes(Some(current), None, false));
    assert!(!observed_owner_supersedes(Some(current), Some(current), false));
    assert!(observed_owner_supersedes(Some(current), Some(current), true));
    assert!(observed_owner_supersedes(Some(sandbox()), Some(current), false));
}

#[test]
fn full_owner_announcement_keeps_only_exact_same_epoch_revocation() {
    let current = agent();
    assert!(observed_owner_advances(None, current, false, false));
    assert!(observed_owner_advances(Some(current), current, false, true));
    assert!(!observed_owner_advances(Some(current), current, true, true));
    assert!(!observed_owner_advances(Some(current), sandbox(), false, true));
    assert!(observed_owner_advances(Some(current), ObservedOwner { epoch: 9, ..sandbox() }, true, false));
}

#[test]
fn full_owner_deadline_is_read_only_for_the_current_bound_owner() {
    let owner = agent();
    assert!(owner_session_needs_clock(Some(owner), Some(owner), true, false));
    assert!(!owner_session_needs_clock(Some(owner), Some(owner), true, true));
    assert!(!owner_session_needs_clock(Some(owner), Some(owner), false, false));
    assert!(!owner_session_needs_clock(Some(owner), Some(sandbox()), true, false));
    assert!(!owner_session_needs_clock(None, Some(owner), true, false));
    assert!(!owner_session_needs_clock(Some(owner), None, true, false));
}

#[test]
fn full_owner_session_uses_strict_deadline_and_the_original_revision_rule() {
    let owner = agent();
    assert!(observed_owner_session_current(Some(owner), Some(owner), true, false, 9, 8, Some(1)));
    assert!(!observed_owner_session_current(Some(owner), Some(owner), true, false, 8, 8, Some(0)));
    assert!(!observed_owner_session_current(Some(owner), Some(owner), true, false, 8, 8, None));
    assert!(!observed_owner_session_current(Some(owner), Some(sandbox()), true, false, 8, 8, Some(1)));
    assert!(observed_owner_session_current(Some(owner), None, false, true, 8, 8, None));
    assert!(!observed_owner_session_current(None, None, false, false, 9, 8, None));
}
