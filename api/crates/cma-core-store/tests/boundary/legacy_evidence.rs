use cma_core_store::{
    agent_commands::{
        legacy_evidence::{
            evidence_error,
            rules::{
                damage_blocks, entry_contradicts, evidence_failure, fold_outcome, fold_step,
                prefix_step, suffix_continues, DispatchPlace, EvidenceFailure, FoldOutcome,
                FoldStep, LogFailure, PrefixStep, PublishedLog,
            },
            EvidenceError,
        },
        reconciliation_filter::Reason,
        ApplyError,
    },
    agent_log_segments::TransactionLogError,
};
use layer2_core::sandbox::{agent_io::CommandLedgerError, store::SandboxStoreError};

const LATER_MESSAGE: DispatchPlace = DispatchPlace {
    message: true,
    first_message: false,
    operation: 7,
    turn: 8,
    last_seq: 9,
};

#[test]
fn only_a_later_message_skips_a_proven_prefix() {
    let published = |segmented, same_agent| {
        Some(PublishedLog {
            segmented,
            same_agent,
        })
    };
    assert_eq!(
        prefix_step(LATER_MESSAGE, published(false, true), None),
        PrefixStep::Suffix
    );
    for other in [None, published(true, true), published(false, false)] {
        assert_eq!(prefix_step(LATER_MESSAGE, other, None), PrefixStep::Prove);
        assert_eq!(
            prefix_step(LATER_MESSAGE, other, Some(true)),
            PrefixStep::Suffix
        );
        assert_eq!(
            prefix_step(LATER_MESSAGE, other, Some(false)),
            PrefixStep::Whole
        );
    }
    let last = DispatchPlace {
        last_seq: 7,
        ..LATER_MESSAGE
    };
    assert_eq!(prefix_step(last, None, Some(true)), PrefixStep::Suffix);
    for place in [
        DispatchPlace {
            message: false,
            ..LATER_MESSAGE
        },
        DispatchPlace {
            first_message: true,
            ..LATER_MESSAGE
        },
        DispatchPlace {
            turn: 7,
            ..LATER_MESSAGE
        },
        DispatchPlace {
            turn: 9,
            ..LATER_MESSAGE
        },
        DispatchPlace {
            last_seq: 6,
            ..LATER_MESSAGE
        },
        DispatchPlace {
            operation: u64::MAX,
            turn: 0,
            last_seq: u64::MAX,
            ..LATER_MESSAGE
        },
    ] {
        // Not even a proven prefix may be skipped.
        assert_eq!(
            prefix_step(place, published(false, true), Some(true)),
            PrefixStep::Whole
        );
        assert_eq!(prefix_step(place, None, None), PrefixStep::Whole);
    }
}

#[test]
fn an_entry_at_the_dispatch_or_turn_must_be_its_own() {
    assert!(!entry_contradicts(7, 7, 8, true, Some(false)));
    assert!(entry_contradicts(7, 7, 8, false, Some(false)));
    assert!(!entry_contradicts(8, 7, 8, false, Some(true)));
    assert!(entry_contradicts(8, 7, 8, false, Some(false)));
    // A control keeps the turn that is already running.
    assert!(!entry_contradicts(8, 7, 8, false, None));
    assert!(entry_contradicts(7, 7, 8, false, None));
    assert!(!entry_contradicts(9, 7, 8, false, Some(false)));
}

#[test]
fn the_first_contradiction_ends_the_fold() {
    for unusable in [false, true] {
        assert_eq!(fold_step(false, unusable, true), FoldStep::Contradict);
        for contradicts in [false, true] {
            assert_eq!(fold_step(true, unusable, contradicts), FoldStep::Skip);
        }
    }
    assert_eq!(fold_step(false, true, false), FoldStep::Skip);
    assert_eq!(fold_step(false, false, false), FoldStep::Observe);
}

#[test]
fn a_contradiction_is_reported_before_an_unusable_entry() {
    assert_eq!(fold_outcome(Some(7), true), FoldOutcome::Contradiction(7));
    assert_eq!(fold_outcome(Some(8), false), FoldOutcome::Contradiction(8));
    assert_eq!(fold_outcome(None, true), FoldOutcome::Unreadable);
    assert_eq!(fold_outcome(None, false), FoldOutcome::Evidence);
}

#[test]
fn a_suffix_fills_its_interval() {
    let mut expected = 7..=8_u64;
    assert!(suffix_continues(expected.next(), Some(7)));
    assert!(!suffix_continues(expected.clone().next(), Some(9)));
    assert!(!suffix_continues(expected.clone().next(), None));
    assert!(suffix_continues(expected.next(), Some(8)));
    assert!(!suffix_continues(expected.clone().next(), Some(9)));
    assert!(suffix_continues(expected.next(), None));
}

#[test]
fn a_gap_is_missing_history_only_in_a_whole_log() {
    assert_eq!(
        evidence_failure(LogFailure::Gap, true),
        EvidenceFailure::MissingBlock
    );
    assert_eq!(
        evidence_failure(LogFailure::Gap, false),
        EvidenceFailure::Conflict
    );
    for whole_log in [false, true] {
        let read = |error| evidence_error(TransactionLogError::Domain(error), whole_log);
        assert!(matches!(
            read(SandboxStoreError::AgentLogCapacityExceeded),
            EvidenceError::Block(Reason::EvidenceCapacity)
        ));
        assert!(matches!(
            read(SandboxStoreError::NotFound),
            EvidenceError::Block(Reason::MissingEvidence)
        ));
        assert!(matches!(
            read(SandboxStoreError::Corrupt("entry".into())),
            EvidenceError::Block(Reason::EvidenceRead)
        ));
        for conflict in [
            SandboxStoreError::Conflict,
            SandboxStoreError::CaptureAdvanced,
        ] {
            assert!(matches!(
                read(conflict),
                EvidenceError::Apply(ApplyError::Domain(CommandLedgerError::Conflict))
            ));
        }
        assert!(matches!(
            read(SandboxStoreError::AdmissionPaused),
            EvidenceError::Apply(ApplyError::Domain(CommandLedgerError::Unavailable))
        ));
        let driver = mongodb::error::Error::custom("driver");
        assert!(matches!(
            evidence_error(TransactionLogError::Driver(driver), whole_log),
            EvidenceError::Apply(ApplyError::Driver(_))
        ));
    }
    let gap = |whole_log| {
        evidence_error(
            TransactionLogError::Domain(SandboxStoreError::SequenceConflict),
            whole_log,
        )
    };
    assert!(matches!(
        gap(true),
        EvidenceError::Block(Reason::MissingEvidence)
    ));
    assert!(matches!(
        gap(false),
        EvidenceError::Apply(ApplyError::Domain(CommandLedgerError::Conflict))
    ));
}

#[test]
fn only_damage_blocks_the_command() {
    assert!(damage_blocks(true));
    assert!(!damage_blocks(false));
    assert!(matches!(
        EvidenceError::from(CommandLedgerError::Corrupt),
        EvidenceError::Block(Reason::EvidenceRead)
    ));
    assert!(matches!(
        EvidenceError::from(CommandLedgerError::Invalid),
        EvidenceError::Apply(ApplyError::Domain(CommandLedgerError::Invalid))
    ));
}
