use cma_conversation_service::revocation_rules::*;

#[test]
fn discovery_has_an_inclusive_cap() {
    assert!(revocation_page(8, 0, false));
    assert!(revocation_page(8, 8, true));
    assert!(!revocation_page(8, 9, false));
    assert!(!revocation_page(8, 0, true));
}

#[test]
fn an_identical_cursor_or_finished_row_cannot_be_discovered() {
    assert!(revocation_discovery_entry(
        RevocationPhase::Pending,
        Some(b"19"),
        b"20"
    ));
    assert!(!revocation_discovery_entry(
        RevocationPhase::Pending,
        Some(b"20"),
        b"20"
    ));
    assert!(!revocation_discovery_entry(
        RevocationPhase::Pending,
        Some(b"20"),
        b"19"
    ));
    assert!(!revocation_discovery_entry(
        RevocationPhase::Effective,
        None,
        b"20"
    ));
    assert!(revocation_discovery_entry(
        RevocationPhase::Pending,
        None,
        b"20"
    ));
}

#[test]
fn only_a_full_page_returns_its_last_key() {
    assert_eq!(revocation_discovery_cursor(2, 2, Some(403)), Some(403));
    assert_eq!(revocation_discovery_cursor(2, 1, Some(597)), None);
}

#[test]
fn an_effective_record_cannot_substitute_the_operation() {
    assert_eq!(
        revocation_capture("original", "different", RevocationPhase::Effective),
        RevocationCapture::WrongOperation
    );
    assert_eq!(
        revocation_capture("original", "original", RevocationPhase::Effective),
        RevocationCapture::AlreadyEffective
    );
    assert_eq!(
        revocation_capture("original", "original", RevocationPhase::Pending),
        RevocationCapture::ReadMembers
    );
}

#[test]
fn a_member_has_the_exact_ordinal_and_epoch() {
    assert!(revocation_member(6, 7, 7, 13, 13));
    assert!(!revocation_member(7, 8, 7, 13, 13));
    assert!(!revocation_member(6, 8, 9, 13, 13));
    assert!(!revocation_member(6, 7, 7, 13, 12));
    assert!(!revocation_member(u32::MAX, 0, u32::MAX, 13, 13));
}

#[test]
fn text_and_number_fields_both_bind_evidence() {
    let original = RetainedIdentity {
        text: ["scope"],
        numbers: [17],
    };
    let wrong_text = RetainedIdentity {
        text: ["other"],
        numbers: [17],
    };
    let wrong_number = RetainedIdentity {
        text: ["scope"],
        numbers: [23],
    };
    assert!(revocation_identity(&original, &original));
    assert!(!revocation_identity(&original, &wrong_text));
    assert!(!revocation_identity(&original, &wrong_number));
}

#[test]
fn finalized_readback_requires_identity_and_effective_phase() {
    let original = RetainedIdentity {
        text: ["operation"],
        numbers: [17],
    };
    let wrong = RetainedIdentity {
        text: ["operation"],
        numbers: [23],
    };
    assert!(revocation_finalized(
        &original,
        &original,
        RevocationPhase::Effective
    ));
    assert!(!revocation_finalized(
        &original,
        &wrong,
        RevocationPhase::Effective
    ));
    assert!(!revocation_finalized(
        &original,
        &original,
        RevocationPhase::Pending
    ));
}

#[test]
fn only_an_exact_retained_barrier_skips_a_write() {
    let original = RetainedIdentity {
        text: ["request"],
        numbers: [3, 5],
    };
    let different = RetainedIdentity {
        text: ["request"],
        numbers: [3, 6],
    };
    assert!(retained_barrier(Some(&original), &original));
    assert!(!retained_barrier(Some(&original), &different));
    assert!(!retained_barrier(None, &original));
}

#[test]
fn completed_members_require_the_original_barrier() {
    assert_eq!(
        member_evidence(true, Some(7)),
        MemberEvidence::ValidateRetained(7)
    );
    assert_eq!(
        member_evidence::<u64>(true, None),
        MemberEvidence::MissingBarrier
    );
    assert_eq!(
        member_evidence(false, Some(13)),
        MemberEvidence::QueryParticipant
    );
}

#[test]
fn only_all_successful_observations_permit_finalization() {
    let empty = revocation_finish::<u64>(0, &[]);
    let all = revocation_finish::<u64>(2, &[Ok(()), Ok(())]);
    let early = revocation_finish(2, &[Err(17u64), Ok(())]);
    let late = revocation_finish(2, &[Ok(()), Err(19u64)]);
    let missing = revocation_finish::<u64>(2, &[Ok(())]);
    let extra = revocation_finish::<u64>(1, &[Ok(()), Ok(())]);
    assert!(empty && all && !early && !late && !missing && !extra);
}
