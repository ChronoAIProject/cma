use cma_core_store::operation_rules::displaced_lease_rules::*;
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind},
    OpExecPhase,
};

#[test]
fn only_an_owned_lease_with_a_stored_fence_is_released() {
    let last = i64::MAX as u64;
    for (owner, fence, expected) in [
        ("", 7, LeaseRelease::Unowned),
        ("", last + 1, LeaseRelease::Unowned),
        ("a", 7, LeaseRelease::Held { fence: 7 }),
        ("a", last, LeaseRelease::Held { fence: i64::MAX }),
        ("a", last + 1, LeaseRelease::Unreadable),
    ] {
        assert_eq!(lease_release(owner, fence), expected, "{owner:?} {fence}");
    }
}

#[test]
fn a_released_lease_has_already_ended() {
    let ended = ended_lease();
    assert_eq!((ended.first_ms, ended.before_now_ms), (1, 1_000));
}

#[test]
fn a_release_names_the_whole_lease() {
    use OpExecPhase::{Executing, FencingRollback};
    let lease = |phase| LeaseObservation {
        kind: MajorOpKind::StartAgent,
        id: "start-1",
        phase,
        fence: 7,
        owner: "member-a",
        until_ms: 50,
        deadline_ms: 90,
        origin: 7,
    };
    for (phase, phases) in [
        (Executing, vec![Executing, FencingRollback]),
        (FencingRollback, vec![FencingRollback]),
    ] {
        let expected = HeldLease {
            row: "agent",
            operation: "start-1",
            kind: MajorOpKind::StartAgent,
            fence: 7,
            owner: "member-a",
            deadline_ms: 90,
            phases,
            end_types: ("int", "long"),
        };
        assert_eq!(held_lease("agent", &lease(phase), 7), expected);
    }
}
