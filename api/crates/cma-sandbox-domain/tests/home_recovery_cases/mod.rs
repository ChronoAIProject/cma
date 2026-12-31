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
