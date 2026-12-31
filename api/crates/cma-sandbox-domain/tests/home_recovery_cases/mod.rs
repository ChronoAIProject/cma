use cma_sandbox_domain::home_recovery::*;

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
