use super::{checked_label, valid_descriptor};

#[test]
fn descriptor_validation_checks_every_member_and_matches_phase_to_reason() {
    for (deferred, has_reason, accepted) in [
        (false, false, true),
        (false, true, false),
        (true, false, false),
        (true, true, true),
    ] {
        assert_eq!(
            valid_descriptor("Sample", &["A-1"], &["_", "A.2"], deferred, has_reason),
            accepted,
        );
    }

    for invalid in ["", "A/B", "A B", "Aé"] {
        assert!(!valid_descriptor(
            "Sample",
            &["A-1", invalid],
            &[],
            false,
            false,
        ));
        assert!(!valid_descriptor(
            "Sample",
            &[],
            &["_", invalid],
            false,
            false,
        ));
    }

    let longest_name = "A".repeat(100);
    let too_long = "A".repeat(101);
    assert!(valid_descriptor(
        "Sample",
        &["A-1", &longest_name],
        &[],
        false,
        false,
    ));
    assert!(!valid_descriptor(
        "Sample",
        &["A-1", &too_long],
        &[],
        false,
        false,
    ));
}

#[test]
fn label_selection_checks_spelling_and_length_before_returning_text() {
    const LABEL_32: &str = concat!("0123456789", "0123456789", "0123456789", "01");
    const LABEL_33: &str = concat!("0123456789", "0123456789", "0123456789", "012");
    let labels = ["", "A/B", LABEL_33, LABEL_32, "B-2"];
    for (index, expected) in [
        (0, None),
        (1, None),
        (2, None),
        (3, Some(LABEL_32)),
        (4, Some("B-2")),
        (5, None),
        (usize::MAX, None),
    ] {
        assert_eq!(checked_label(&labels, index), expected);
    }
    assert_eq!(checked_label(&[], 0), None);
}
