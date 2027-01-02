use cma_core_store::operation_rules::startup_notice_rules::*;

#[test]
fn notice_log_uses_only_the_first_exact_entry() {
    use NoticeLogStep as Step;
    let first = 41u16;
    let entries = [first, 42];
    let kind = 70u32;
    let mut notice = NoticeLog {
        expected_agent: "agent",
        expected_digest: "digest",
        witness_digest: Some("digest"),
        witness_sequence: Some(8),
        log_head: 8,
        segmented: None,
        legacy: None,
        entry: None,
        entry_digest: None,
    };
    for sequence in [None, Some(-1), Some(0), Some(9)] {
        notice.witness_sequence = sequence;
        assert_eq!(startup_notice_log_step(&notice), Step::Refused);
    }
    notice.witness_sequence = Some(8);
    assert_eq!(
        startup_notice_log_step(&notice),
        Step::ReadSegments {
            after: 7,
            through: 8
        }
    );
    notice.segmented = Some(None);
    assert_eq!(startup_notice_log_step(&notice), Step::ReadLegacy(8));
    notice.legacy = Some(Some(&first));
    assert_eq!(startup_notice_log_step(&notice), Step::Inspect(&first));
    notice.segmented = Some(Some(&[]));
    assert_eq!(startup_notice_log_step(&notice), Step::Refused);
    notice.segmented = Some(Some(&entries));
    assert_eq!(startup_notice_log_step(&notice), Step::Inspect(&first));
    notice.entry = Some(NoticeLogEntry {
        agent: "agent",
        sequence: 7,
        sign_in_kind: Some(&kind),
    });
    assert_eq!(startup_notice_log_step(&notice), Step::Refused);
    notice.entry.as_mut().unwrap().sequence = 8;
    assert_eq!(startup_notice_log_step(&notice), Step::Digest(&kind));
    notice.entry_digest = Some("different");
    assert_eq!(startup_notice_log_step(&notice), Step::Refused);
    notice.entry_digest = Some("digest");
    assert_eq!(startup_notice_log_step(&notice), Step::Recorded);
    notice.entry.as_mut().unwrap().agent = "other";
    assert_eq!(startup_notice_log_step(&notice), Step::Refused);
    notice.entry.as_mut().unwrap().agent = "agent";
    notice.entry.as_mut().unwrap().sign_in_kind = None;
    assert_eq!(startup_notice_log_step(&notice), Step::Refused);
    notice.witness_digest = None;
    assert_eq!(startup_notice_log_step(&notice), Step::Refused);
}

#[test]
fn notice_revision_reports_numbering_failures_in_original_order() {
    use NoticeRevision as Answer;
    let limit = i64::MAX as u64;
    assert_eq!(
        startup_notice_revision("operation", 9, limit + 1, limit + 1),
        Answer::InvalidPrior
    );
    assert_eq!(
        startup_notice_revision("operation", 9, limit, limit + 1),
        Answer::RevisionOverflow
    );
    assert_eq!(
        startup_notice_revision("operation", 9, limit - 1, limit + 1),
        Answer::InvalidHead
    );
    assert_eq!(
        startup_notice_revision("operation", 9, limit - 1, limit),
        Answer::SequenceOverflow
    );
    assert_eq!(
        startup_notice_revision("operation", 9, limit - 1, limit - 1),
        Answer::Numbered {
            operation: "operation",
            origin: 9,
            prior: i64::MAX - 1,
            revision: i64::MAX,
            sequence: i64::MAX
        }
    );
    assert_eq!(
        startup_notice_revision("operation", limit + 1, 3, 5),
        Answer::InvalidOrigin
    );
    assert_eq!(
        startup_notice_revision("operation", 9, 3, 5),
        Answer::Numbered {
            operation: "operation",
            origin: 9,
            prior: 3,
            revision: 4,
            sequence: 6
        }
    );
}

#[test]
fn notice_digest_refuses_absent_or_foreign_text() {
    assert!(startup_notice_open_digest(Some("original"), "original"));
    assert!(!startup_notice_open_digest(Some("foreign"), "original"));
    assert!(!startup_notice_open_digest(None, "original"));
}

#[test]
fn notice_claim_keeps_the_original_operation_and_revision() {
    use NoticeClaimCoordinate::{Operation, Revision};
    assert!(startup_notice_claim_coordinate(Operation {
        stored: Some("fixture"),
        expected: "fixture"
    }));
    assert!(!startup_notice_claim_coordinate(Operation {
        stored: None,
        expected: "fixture"
    }));
    assert!(!startup_notice_claim_coordinate(Operation {
        stored: Some("foreign"),
        expected: "fixture"
    }));
    assert!(startup_notice_claim_coordinate(Revision {
        stored: Some(7),
        expected: 7
    }));
    assert!(!startup_notice_claim_coordinate(Revision {
        stored: Some(8),
        expected: 7
    }));
    assert!(!startup_notice_claim_coordinate(Revision {
        stored: None,
        expected: 7
    }));
}
