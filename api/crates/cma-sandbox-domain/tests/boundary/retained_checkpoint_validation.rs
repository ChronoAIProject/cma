use cma_sandbox_domain::retained_checkpoint_validation::*;
use cma_sandbox_domain::status::SandboxStatus;
use std::cmp::Ordering;

const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[test]
fn checkpoint_history_rejects_orphan_or_nonincreasing_epoch() {
    assert!(checkpoint_history_presence(false, false));
    assert!(checkpoint_history_presence(true, false));
    assert!(checkpoint_history_presence(true, true));
    assert!(!checkpoint_history_presence(false, true));
    assert!(!checkpoint_history_epoch(None, 5));
    assert!(!checkpoint_history_epoch(Some(5), 5));
    assert!(!checkpoint_history_epoch(Some(4), 5));
    assert!(checkpoint_history_epoch(Some(6), 5));
}

#[test]
fn rotation_accounting_requires_joint_count_and_parsed_time() {
    for (rotations, timestamp, accepted) in [
        (0, None, true),
        (1, None, false),
        (0, Some(Some(0)), false),
        (1, Some(None), false),
        (1, Some(Some(0)), true),
    ] {
        assert_eq!(rotation_accounting_valid(rotations, timestamp), accepted);
    }
}

#[test]
fn retirement_archive_keeps_original_header_digests_and_phase() {
    let operation = "01234567-89ab-cdef-0123-456789abcdef";
    assert!(retirement_archive_header(1, false, operation, operation));
    assert!(!retirement_archive_header(
        1,
        false,
        &operation.to_uppercase(),
        operation
    ));
    assert!(!retirement_archive_header(2, false, operation, operation));
    assert!(!retirement_archive_header(1, true, operation, operation));

    assert!(retirement_archive_digests(DIGEST, DIGEST, DIGEST));
    let upper = DIGEST.to_uppercase();
    assert!(!retirement_archive_digests(&upper, DIGEST, DIGEST));
    assert!(!retirement_archive_digests(DIGEST, &upper, DIGEST));
    assert!(!retirement_archive_digests(DIGEST, DIGEST, &upper));

    assert!(retirement_archive_phase(SandboxStatus::Retiring, false));
    assert!(retirement_archive_phase(SandboxStatus::Retired, true));
    assert!(!retirement_archive_phase(SandboxStatus::Retired, false));
    assert!(!retirement_archive_phase(SandboxStatus::Active, true));
}

#[test]
fn checkpoint_record_and_conversations_keep_original_evidence() {
    assert!(checkpoint_record_valid(
        1,
        "object",
        DIGEST,
        DIGEST,
        Some(0)
    ));
    assert!(!checkpoint_record_valid(
        0,
        "object",
        DIGEST,
        DIGEST,
        Some(0)
    ));
    assert!(!checkpoint_record_valid(
        1,
        " \u{2002}",
        DIGEST,
        DIGEST,
        Some(0)
    ));
    assert!(!checkpoint_record_valid(
        1,
        "object",
        DIGEST,
        "short",
        Some(0)
    ));
    assert!(!checkpoint_record_valid(1, "object", DIGEST, DIGEST, None));

    let last = "é".repeat(256);
    let too_long = format!("{last}a");
    assert!(checkpoint_conversation_valid(
        "agent", &last, DIGEST, None, true
    ));
    assert!(checkpoint_conversation_valid(
        "agent",
        &last,
        DIGEST,
        Some(Ordering::Less),
        true
    ));
    assert!(!checkpoint_conversation_valid(
        "agent", &too_long, DIGEST, None, true
    ));
    for bad_order in [Ordering::Equal, Ordering::Greater] {
        assert!(!checkpoint_conversation_valid(
            "agent",
            &last,
            DIGEST,
            Some(bad_order),
            true
        ));
    }
    assert!(!checkpoint_conversation_valid(
        "agent",
        &last,
        DIGEST,
        Some(Ordering::Less),
        false
    ));
    assert!(checkpoint_manifest_matches(DIGEST, DIGEST));
    assert!(!checkpoint_manifest_matches(DIGEST, &DIGEST.to_uppercase()));
}

#[test]
fn checkpoint_lengths_keep_unsigned_word_boundary() {
    assert_eq!(checkpoint_framed_length(0), Some(0));
    assert_eq!(checkpoint_framed_length(u64::MAX as u128), Some(u64::MAX));
    assert_eq!(checkpoint_framed_length(u64::MAX as u128 + 1), None);
}
