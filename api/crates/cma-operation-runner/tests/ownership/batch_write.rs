use cma_operation_runner::agent_ownership::{
    batch_write::{
        batch_receipt_count_matches, batch_write_plan, BatchWritePlan, RenewalBatchReceipt,
    },
    OwnershipError,
};

#[test]
fn batch_write_distinguishes_commit_abort_and_uncertainty() {
    let lost = OwnershipError::Unavailable("batch reply lost".into());
    let invalid = OwnershipError::Invalid("bad transaction".into());
    for (receipt, expected) in [
        (
            Some(Ok(RenewalBatchReceipt::Committed([13u8, 17]))),
            BatchWritePlan::Apply([13, 17]),
        ),
        (
            Some(Ok(RenewalBatchReceipt::PartialMatchAborted)),
            BatchWritePlan::CheckPartialFallback,
        ),
        (Some(Err(lost)), BatchWritePlan::CheckUnconfirmedObservation),
        (Some(Err(invalid.clone())), BatchWritePlan::Reject(invalid)),
        (None, BatchWritePlan::ContainTimedOut),
    ] {
        assert_eq!(batch_write_plan(receipt), expected);
    }
}

#[test]
fn batch_receipt_counts_require_the_whole_set_without_duplicates() {
    for (owners, received, distinct, valid) in [
        (3, 3, 3, true),
        (3, 3, 2, false),
        (3, 4, 3, false),
        (3, 2, 2, false),
        (3, 4, 4, false),
        (0, 0, 0, true),
        (usize::MAX, usize::MAX, usize::MAX, true),
    ] {
        assert_eq!(
            batch_receipt_count_matches(owners, received, distinct),
            valid
        );
    }
}
