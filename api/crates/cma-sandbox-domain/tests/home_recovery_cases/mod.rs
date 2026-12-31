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
