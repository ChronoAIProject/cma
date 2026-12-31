use cma_operation_runner::receiver::ReceiverQuiescence;
use cma_sandbox_ops::worker::authority_rules::*;

#[test]
fn prepared_member_rule() {
    assert!(prepared_member(
        "uid",
        "uid",
        "claim",
        "claim",
        Some("member"),
        "member"
    ));
    assert!(!prepared_member(
        "uid",
        "uid",
        "claim",
        "claim",
        Some("foreign"),
        "member"
    ));
    assert!(!prepared_member(
        "uid",
        "uid-other",
        "claim",
        "claim",
        Some("member"),
        "member"
    ));
    assert!(!prepared_member(
        "uid", "uid", "claim", "claim", None, "member"
    ));
}
#[test]
fn nonexecuting_source_rule() {
    assert!(nonexecuting_source(false, true, true));
    assert!(!nonexecuting_source(true, true, true));
    assert!(!nonexecuting_source(false, false, true));
    assert!(!nonexecuting_source(false, true, false));
}
#[test]
fn retained_rollback_matches_rule() {
    let target = ReceiverQuiescence::Allocation {
        id: "allocation",
        claim: Some(("claim", "7")),
        controller: Some(("controller", "4")),
    };
    assert!(retained_rollback_matches(
        "s", "s", "op", "op", 7, 7, target, target
    ));
    assert!(!retained_rollback_matches(
        "s", "s", "op", "op", 7, 8, target, target
    ));
    assert!(!retained_rollback_matches(
        "s", "s", "old", "op", 7, 7, target, target
    ));
    assert!(!retained_rollback_matches(
        "old", "s", "op", "op", 7, 7, target, target
    ));
    let wrong_targets = [
        ReceiverQuiescence::Allocation {
            id: "other",
            claim: Some(("claim", "7")),
            controller: Some(("controller", "4")),
        },
        ReceiverQuiescence::Allocation {
            id: "allocation",
            claim: Some(("claim", "8")),
            controller: Some(("controller", "4")),
        },
        ReceiverQuiescence::Allocation {
            id: "allocation",
            claim: Some(("claim", "7")),
            controller: Some(("other", "4")),
        },
        ReceiverQuiescence::Allocation {
            id: "allocation",
            claim: Some(("claim", "7")),
            controller: Some(("controller", "5")),
        },
        ReceiverQuiescence::Allocation {
            id: "allocation",
            claim: Some(("claim", "7")),
            controller: None,
        },
        ReceiverQuiescence::AgentSlot {
            runtime: "allocation",
            boot: "boot",
            slot: "slot",
            fence: 7,
        },
    ];
    for wrong in wrong_targets {
        assert!(!retained_rollback_matches(
            "s", "s", "op", "op", 7, 7, target, wrong
        ));
    }
}
#[test]
fn restore_pin_rule() {
    assert!(restore_pin(Some(("old", false)), "current"));
    assert!(restore_pin(Some(("current", true)), "current"));
    assert!(!restore_pin(Some(("old", true)), "current"));
    assert!(!restore_pin(None, "current"));
}
#[test]
fn receiver_matches_rule() {
    let observed = || ReceiverCoordinates {
        sandbox: "s",
        generation: 7,
        home: "h",
        boot: "a",
    };
    assert!(receiver_matches(Some(observed()), observed()));
    let mut wrong = observed();
    wrong.boot = "different";
    assert!(!receiver_matches(Some(wrong), observed()));
    assert!(!receiver_matches(None, observed()));
}

#[test]
fn claim_matches_rule() {
    assert!(claim_matches("s", "s", "owner", "owner"));
    assert!(!claim_matches("s", "s", "foreigner", "owner"));
    assert!(!claim_matches("other", "s", "owner", "owner"));
}

#[test]
fn rollback_requested_rule() {
    assert!(rollback_requested(None, "new", false));
    assert!(rollback_requested(Some("op"), "op", true));
    assert!(!rollback_requested(Some("op"), "op", false));
    assert!(!rollback_requested(Some("old"), "op", true));
}

#[test]
fn lifecycle_roster_fits_rule() {
    assert!(lifecycle_roster_fits(256, 256));
    assert!(!lifecycle_roster_fits(257, 256));
    assert!(!lifecycle_roster_fits(usize::MAX, 256));
}
