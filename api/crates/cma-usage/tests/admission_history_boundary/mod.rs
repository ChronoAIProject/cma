use cma_usage::{
    admission::AdmissionCeilings,
    admission_history_rules::{
        admission_history_census, admission_history_commit, admission_history_digits,
        admission_history_read, admission_history_start, HistoryCommitPlan, HistoryCommitResult,
        HistoryReadPlan, HistoryReadResult, HistoryStartPlan, HistoryStartResult,
    },
    admission_history_shape::{
        admission_history_chain, admission_history_head, admission_history_link,
        admission_history_policy, HistoryLink,
    },
};

#[test]
fn admission_history_revision_digits_keep_the_original_twenty_byte_format() {
    for value in [0, 9, 10, 43, 100, i64::MAX as u64, u64::MAX] {
        assert_eq!(
            admission_history_digits(value, 20),
            format!("{value:020}").as_bytes()
        );
    }
}

#[test]
fn admission_history_only_retries_the_original_start_read_and_commit_outcomes() {
    assert!(matches!(
        admission_history_start::<u64>(HistoryStartResult::Started),
        HistoryStartPlan::Read
    ));
    assert!(matches!(
        admission_history_start::<u64>(HistoryStartResult::Transient),
        HistoryStartPlan::Retry
    ));
    assert!(matches!(
        admission_history_start(HistoryStartResult::Failed(71)),
        HistoryStartPlan::Refuse(71)
    ));
    assert!(matches!(
        admission_history_read::<u64, u64, u64, u64>(HistoryReadResult::CensusFailed(72)),
        HistoryReadPlan::AbortAndRefresh(72)
    ));
    assert!(matches!(
        admission_history_read::<u64, u64, u64, u64>(HistoryReadResult::TransientDriver),
        HistoryReadPlan::AbortAndRetry
    ));
    assert!(matches!(
        admission_history_read::<u64, u64, u64, u64>(HistoryReadResult::InvalidRecord(73)),
        HistoryReadPlan::AbortAndRefuseRecord(73)
    ));
    assert_eq!(
        admission_history_census(Ok(()), "unavailable"),
        "unavailable"
    );
    assert_eq!(
        admission_history_census(Err("index_missing"), "unavailable"),
        "index_missing"
    );
    assert!(matches!(
        admission_history_commit::<u64, i64>(HistoryCommitResult::Acknowledged, Some(-2)),
        HistoryCommitPlan::ReportDriftAndReturn(-2)
    ));
    assert!(matches!(
        admission_history_commit::<u64, i64>(HistoryCommitResult::Acknowledged, None),
        HistoryCommitPlan::Return
    ));
    assert!(matches!(
        admission_history_commit(HistoryCommitResult::Unknown(74), Some(-2)),
        HistoryCommitPlan::Refuse(74)
    ));
}

#[test]
fn admission_history_requires_the_exact_head_and_every_adjacent_change() {
    let policy = AdmissionCeilings::default();
    let other_owner_limit = AdmissionCeilings {
        owner_active_sessions: Some(4),
        ..Default::default()
    };
    assert!(admission_history_policy(&policy, &policy));
    assert!(!admission_history_policy(&policy, &other_owner_limit));
    assert!(admission_history_head(25, 20, 20, true));
    assert!(!admission_history_head(25, 20, 19, true));
    assert!(!admission_history_head(25, 20, 20, false));

    let link = |revision| HistoryLink {
        revision,
        old: &policy,
        new: &policy,
    };
    assert!(admission_history_link(&link(9), &link(8)));
    assert!(!admission_history_link(&link(0), &link(u64::MAX)));
    assert!(admission_history_chain(9, 3, true, &[link(9), link(8), link(7)]));
    assert!(!admission_history_chain(9, 3, true, &[link(9), link(8), link(6)]));
    assert!(!admission_history_chain(9, 3, false, &[link(9), link(8), link(7)]));
    assert!(!admission_history_chain(9, 4, true, &[link(9), link(8), link(7)]));
    assert!(!admission_history_chain(9, 2, true, &[
        link(9),
        HistoryLink {
            revision: 8,
            old: &policy,
            new: &other_owner_limit
        },
    ]));
}
