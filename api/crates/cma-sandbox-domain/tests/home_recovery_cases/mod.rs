use cma_sandbox_domain::home_recovery::*;
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};

#[test]
fn a_pause_notice_is_a_short_plain_text() {
    assert!(resume_notice_valid(None));
    assert!(resume_notice_valid(Some("Paused by the owner")));
    assert!(resume_notice_valid(Some(&"a".repeat(512))));
    for refused in ["", " ", "\u{3000}", "a\n", "a\u{85}"] {
        assert!(!resume_notice_valid(Some(refused)), "{refused:?}");
    }
    assert!(!resume_notice_valid(Some(&"a".repeat(513))));
    assert!(!resume_notice_valid(Some(&"\u{e9}".repeat(257))));
}

#[test]
fn a_retained_home_names_its_attachment_and_a_reserved_generation() {
    assert!(home_recovery_valid("home", Some("home"), 1, 4, None));
    assert!(home_recovery_valid(
        "home",
        Some("home"),
        4,
        4,
        Some("Paused")
    ));
    for (recorded, attached, generation, notice) in [
        ("home", None, 4, None),
        ("home", Some("other"), 4, None),
        ("home", Some("home"), 0, None),
        ("home", Some("home"), 5, None),
        ("home", Some("home"), 4, Some("")),
    ] {
        assert!(!home_recovery_valid(
            recorded, attached, generation, 4, notice
        ));
    }
}

#[test]
fn a_claim_ends_with_release_or_cleanup() {
    assert!(claim_is_retained(false, None));
    assert!(claim_is_retained(false, Some((false, false))));
    for (released, pool) in [
        (true, None),
        (true, Some((false, false))),
        (false, Some((true, false))),
        (false, Some((false, true))),
    ] {
        assert!(!claim_is_retained(released, pool));
    }
}

#[test]
fn a_pool_record_decides_its_claim_before_the_receipt() {
    let from_pool = |pool: (Option<(&'static str, u8)>, u8)| {
        native_claim_source(
            Some(pool),
            |claim, request| claim.1 == request,
            || panic!("the receipt was read"),
        )
    };
    assert_eq!(from_pool((Some(("pool", 1)), 1)), Some(("pool", 1)));
    assert_eq!(from_pool((Some(("pool", 1)), 2)), None);
    assert_eq!(from_pool((None, 1)), None);
    for received in [Some("receipt"), None] {
        let claim = native_claim_source(
            None::<(Option<&str>, u8)>,
            |_, _| panic!("no pool claim was recorded"),
            || received,
        );
        assert_eq!(claim, received);
    }
}

#[test]
fn a_received_claim_needs_all_four_identities() {
    assert!(received_claim_named("claim", "uid", "1", "sandbox"));
    for (name, uid, version, sandbox) in [
        ("", "uid", "1", "sandbox"),
        ("claim", "", "1", "sandbox"),
        ("claim", "uid", "", "sandbox"),
        ("claim", "uid", "1", ""),
    ] {
        assert!(!received_claim_named(name, uid, version, sandbox));
    }
}

#[test]
fn an_unpublished_runtime_is_valid_and_stopped() {
    assert_eq!(unpublished_runtime_stopped::<&str>(None), Ok(true));
    assert_eq!(
        unpublished_runtime_stopped::<&str>(Some((Ok(()), true))),
        Ok(true)
    );
    assert_eq!(
        unpublished_runtime_stopped::<&str>(Some((Ok(()), false))),
        Ok(false)
    );
    for stopped in [false, true] {
        assert_eq!(
            unpublished_runtime_stopped(Some((Err("invalid"), stopped))),
            Err("invalid")
        );
    }
}

#[test]
fn the_current_runtime_is_retained_before_a_suspended_one() {
    use cma_sandbox_domain::home_recovery::retained_runtime;

    assert_eq!(
        retained_runtime(Some("current"), Some("suspended")),
        Some("current")
    );
    assert_eq!(retained_runtime(None, Some("suspended")), Some("suspended"));
    assert_eq!(retained_runtime(None::<&str>, None), None);
}

#[test]
fn only_the_held_executing_revive_uses_its_recorded_home() {
    use cma_sandbox_domain::home_recovery::revive_holds_home;
    use cma_sandbox_domain::lease::MajorOpKind::{self, PauseSandbox, ReviveSandbox};
    use cma_sandbox_domain::OpExecPhase::{self, Executing, FencingRollback};

    let decide = |kind: MajorOpKind, phase: OpExecPhase, lease: Option<u8>, home: Option<u8>| {
        let same = |stored: u8, verified: u8| stored == verified;
        revive_holds_home(kind, phase, (lease, 7), (home, 9), same, same)
    };
    assert!(decide(ReviveSandbox, Executing, Some(7), Some(9)));
    assert!(!decide(PauseSandbox, Executing, Some(7), Some(9)));
    assert!(!decide(ReviveSandbox, FencingRollback, Some(7), Some(9)));
    for (lease, home) in [
        (None, Some(9)),
        (Some(8), Some(9)),
        (Some(7), None),
        (Some(7), Some(8)),
    ] {
        assert!(!decide(ReviveSandbox, Executing, lease, home));
    }
}

#[test]
fn resume_permit_keeps_the_exact_stopped_home_observation() {
    use cma_sandbox_domain::home_recovery::retained_home_resume_permit_matches;

    let stopped = ("controller", "v3");
    assert!(retained_home_resume_permit_matches(
        stopped,
        ("controller", "v3")
    ));
    assert!(!retained_home_resume_permit_matches(
        stopped,
        ("controller", "v4")
    ));
    assert!(!retained_home_resume_permit_matches(
        stopped,
        ("other", "v3")
    ));
}

#[test]
fn home_recovery_refuses_unreadable_or_missing_attachment() {
    assert!(observed_home_recovery(
        "home",
        Some(Ok::<_, u8>("home")),
        4,
        4,
        None
    ));
    assert!(!observed_home_recovery::<u8>("home", None, 4, 4, None));
    assert!(!observed_home_recovery("home", Some(Err(7u8)), 4, 4, None));
    assert!(!observed_home_recovery(
        "home",
        Some(Ok::<_, u8>("foreign")),
        4,
        4,
        None
    ));
}

#[test]
fn quiescence_keeps_the_original_record_error() {
    assert_eq!(home_quiescence(None, "not stopped"), Ok(()));
    assert_eq!(home_quiescence(Some((Ok(()), true)), "not stopped"), Ok(()));
    assert_eq!(
        home_quiescence(Some((Ok(()), false)), "not stopped"),
        Err("not stopped")
    );
    assert_eq!(
        home_quiescence(Some((Err("invalid record"), true)), "not stopped"),
        Err("invalid record")
    );
}

#[test]
fn detached_claim_requires_both_validations_before_its_four_names() {
    use ReceivedHomeClaim::*;
    let valid = Ok::<(), &str>(());
    let invalid = Err::<(), &str>("foreign");
    let view = Some(Some((9, "claim", "uid", "version", "sandbox")));
    assert_eq!(
        received_home_claim::<i32, _>(Some(&valid), None, None),
        ReadAuthority
    );
    assert_eq!(
        received_home_claim(Some(&valid), view, None),
        ReadRequest(9)
    );
    assert_eq!(
        received_home_claim(Some(&invalid), view, Some(&valid)),
        Refused
    );
    assert_eq!(
        received_home_claim(Some(&valid), view, Some(&invalid)),
        Refused
    );
    assert_eq!(
        received_home_claim(Some(&valid), view, Some(&valid)),
        Accepted(9)
    );
    for (name, uid, version, sandbox) in [
        ("", "uid", "version", "sandbox"),
        ("claim", "", "version", "sandbox"),
        ("claim", "uid", "", "sandbox"),
        ("claim", "uid", "version", ""),
    ] {
        assert_eq!(
            received_home_claim(
                Some(&valid),
                Some(Some((9, name, uid, version, sandbox))),
                Some(&valid)
            ),
            Refused
        );
    }
}

#[test]
fn an_attachment_requires_a_receipt_and_unreleased_home() {
    assert_eq!(retained_home_attachment(false, Some(7)), Some(7));
    assert_eq!(retained_home_attachment(true, Some(7)), None);
    assert_eq!(retained_home_attachment::<u8>(false, None), None);
}
