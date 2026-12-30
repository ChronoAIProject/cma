use cma_sandbox_ops::worker::authority_rules::*;

fn prepared<'a>(observed_uid: &'a str, observed_revision: &'a str) -> PreparedRollbackFacts<'a> {
    PreparedRollbackFacts {
        prepared_operation: true,
        admitted_sandbox: "s",
        parent_sandbox: "s",
        admitted_allocation: "allocation",
        derived_allocation: "allocation",
        observed_claim_uid: observed_uid,
        admitted_claim_uid: "uid",
        observed_claim_revision: observed_revision,
        admitted_claim_revision: "v1",
        claim_generation: 7,
        admitted_generation: 7,
        binding_generation: Some(7),
        boot_bound: true,
    }
}
#[test]
fn prepared_rollback_rule() {
    assert!(prepared_rollback(prepared("uid", "v1")));
    assert!(!prepared_rollback(prepared("uid", "v2")));
    assert!(!prepared_rollback(prepared("replaced", "v1")));
    let mut replaced = prepared("uid", "v1");
    replaced.binding_generation = Some(8);
    assert!(!prepared_rollback(replaced));
}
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
    assert!(retained_rollback_matches(
        "s", "s", "op", "op", 7, 7, true, true
    ));
    assert!(!retained_rollback_matches(
        "s", "s", "op", "op", 7, 8, true, true
    ));
    assert!(!retained_rollback_matches(
        "s", "s", "old", "op", 7, 7, true, true
    ));
    assert!(!retained_rollback_matches(
        "s", "s", "op", "op", 7, 7, true, false
    ));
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
