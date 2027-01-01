use cma_core_store::sandbox_storage::legacy_sessions::rules::*;

#[test]
fn legacy_session_targets_require_the_bounded_identity() {
    assert!(legacy_field_count(3));
    assert!(!legacy_field_count(2));
    assert!(!legacy_field_count(4));
    assert!(valid_legacy_target(LegacySessionTarget::Sandbox("sbx_one")));
    assert!(!valid_legacy_target(LegacySessionTarget::Sandbox(
        "\u{2003}"
    )));
    assert!(valid_legacy_target(LegacySessionTarget::Lease {
        sandbox: "sbx_one",
        session: &"界".repeat(42),
    }));
    assert!(!valid_legacy_target(LegacySessionTarget::Lease {
        sandbox: "sbx_one",
        session: &"界".repeat(43),
    }));
    assert!(valid_legacy_timed_target(
        LegacySessionTarget::Sandbox("sbx_one"),
        || Some(0)
    ));
    assert!(!valid_legacy_timed_target(
        LegacySessionTarget::Sandbox("sbx_one"),
        || None
    ));
    assert!(!valid_legacy_timed_target(
        LegacySessionTarget::Sandbox(" "),
        || panic!("an invalid target cannot read the timestamp")
    ));
}

#[test]
fn legacy_session_write_preserves_the_parent_fence_and_refusal() {
    use LegacySessionWrite::{Close, ParentFence, Renew};
    use LegacyWriteRefusal::{MissingSession, ParentConflict};

    assert_eq!(legacy_session_write(Renew, 1), Ok(true));
    assert_eq!(legacy_session_write(Close, 1), Ok(true));
    assert_eq!(legacy_session_write(ParentFence, 1), Ok(false));
    for count in [0, 2, u64::MAX] {
        assert_eq!(legacy_session_write(Renew, count), Err(MissingSession));
        assert_eq!(legacy_session_write(Close, count), Ok(false));
        assert_eq!(
            legacy_session_write(ParentFence, count),
            Err(ParentConflict)
        );
    }
}

#[test]
fn each_refusal_selects_its_own_answer() {
    for (refusal, answer) in [
        (LegacyWriteRefusal::MissingSession, "not found"),
        (LegacyWriteRefusal::ParentConflict, "conflict"),
    ] {
        let answers = LegacyRefusalAnswers {
            not_found: "not found",
            conflict: "conflict",
        };
        assert_eq!(legacy_refusal_answer(refusal, answers), answer);
    }
}
