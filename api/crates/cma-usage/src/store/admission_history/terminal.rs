//! Deliver the result of the existing guarded MongoDB commit.

use crate::{
    admission_counts::{AdmissionCapacityCounts, PendingHomesObservation},
    admission_history_rules::{admission_history_commit, HistoryCommitPlan, HistoryCommitResult},
};
use cma_kit_mongo::transactions::CommitResolution;
use mongodb::error::Error;

pub struct VerifiedDrift {
    pub pending: u64,
    pub expected: u64,
    pub drift: i64,
}

pub(super) enum HistoryFinished {
    Return,
    Retry,
    Refuse(Error),
}

// formal: core — Apply the proved commit plan to the actual acknowledgement and verified census before delivering the result or reporting drift. | admission_history_rules::admission_history_commit
pub(super) fn finish_history_commit(
    outcome: CommitResolution<Error>,
    counts: &AdmissionCapacityCounts,
    report_drift: fn(VerifiedDrift),
) -> HistoryFinished {
    let outcome = match outcome {
        CommitResolution::Committed => HistoryCommitResult::Acknowledged,
        CommitResolution::Retry(_) => HistoryCommitResult::Retry,
        CommitResolution::Unknown(error) => HistoryCommitResult::Unknown(error),
        CommitResolution::Failed(error) => HistoryCommitResult::Failed(error),
    };
    let verified = match &counts.pending_homes {
        PendingHomesObservation::Verified {
            expected_pending_launch_homes,
            pending_launch_homes_drift,
        } => Some(VerifiedDrift {
            pending: counts.pending_launch_homes,
            expected: *expected_pending_launch_homes,
            drift: *pending_launch_homes_drift,
        }),
        _ => None,
    };
    match admission_history_commit(outcome, verified) {
        HistoryCommitPlan::Return => HistoryFinished::Return,
        HistoryCommitPlan::ReportDriftAndReturn(drift) => {
            report_drift(drift);
            HistoryFinished::Return
        }
        HistoryCommitPlan::Retry => HistoryFinished::Retry,
        HistoryCommitPlan::Refuse(error) => HistoryFinished::Refuse(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admission_history_terminal_reports_drift_only_with_acknowledgement() {
        fn verify_drift(drift: VerifiedDrift) {
            assert_eq!((drift.pending, drift.expected, drift.drift), (3, 5, 2));
        }
        fn refuse_drift(_: VerifiedDrift) {
            panic!("a snapshot without a verified acknowledgement cannot report drift");
        }

        let counts = AdmissionCapacityCounts {
            pending_launch_homes: 3,
            pending_homes: PendingHomesObservation::Verified {
                expected_pending_launch_homes: 5,
                pending_launch_homes_drift: 2,
            },
            ..AdmissionCapacityCounts::default()
        };
        assert!(matches!(
            finish_history_commit(CommitResolution::Committed, &counts, verify_drift),
            HistoryFinished::Return
        ));
        assert!(matches!(
            finish_history_commit(
                CommitResolution::Committed,
                &AdmissionCapacityCounts::default(),
                refuse_drift,
            ),
            HistoryFinished::Return
        ));
        let uncertain = finish_history_commit(
            CommitResolution::Unknown(Error::custom(83u32)),
            &counts,
            refuse_drift,
        );
        let HistoryFinished::Refuse(error) = uncertain else {
            panic!("an unknown commit remains a failure");
        };
        assert_eq!(error.get_custom::<u32>(), Some(&83));
        assert!(matches!(
            finish_history_commit(CommitResolution::Retry(Error::custom(84u32)), &counts, refuse_drift),
            HistoryFinished::Retry
        ));
        let failed = finish_history_commit(
            CommitResolution::Failed(Error::custom(85u32)),
            &counts,
            refuse_drift,
        );
        let HistoryFinished::Refuse(error) = failed else {
            panic!("a failed commit preserves the driver's error");
        };
        assert_eq!(error.get_custom::<u32>(), Some(&85));
    }
}
