use cma_operation_runner::fenced_timeout::cold_progress_commit_rules::{
    cold_progress_commit, ColdProgressAction, ColdProgressCommit, ColdProgressObservation,
};
use vstd::prelude::*;

verus! {

pub fn check_cold_progress_commit(attempt: usize, limit: usize, transient: bool, error: u64) {
    let start = cold_progress_commit::<u8, u64, u16>(
        attempt, limit, ColdProgressObservation::StartFailed { error, transient },
    );
    let driver = cold_progress_commit::<u8, u64, u16>(
        attempt, limit, ColdProgressObservation::DriverFailed { error, transient },
    );
    let applied = cold_progress_commit::<u8, u64, u16>(0, 2, ColdProgressObservation::Applied);
    let refusal = cold_progress_commit::<u8, u64, u16>(0, 2, ColdProgressObservation::Refused(9));
    let domain = cold_progress_commit::<u8, u64, u16>(0, 2, ColdProgressObservation::DomainFailed(42));
    let committed = cold_progress_commit::<u8, u64, u16>(
        1, 2, ColdProgressObservation::Commit(ColdProgressCommit::Committed),
    );
    let retry = cold_progress_commit::<u8, u64, u16>(
        0, 2, ColdProgressObservation::Commit(ColdProgressCommit::Retry),
    );
    let exhausted = cold_progress_commit::<u8, u64, u16>(
        1, 2, ColdProgressObservation::Commit(ColdProgressCommit::Retry),
    );
    let unresolved = cold_progress_commit::<u8, u64, u16>(
        0, 2, ColdProgressObservation::Commit(ColdProgressCommit::Unresolved),
    );
    let ghost has_attempt = transient && attempt as int + 1 < limit as int;
    assert((start is Retry <==> has_attempt) && (!has_attempt ==> start == ColdProgressAction::DriverError(error)) && (driver is AbortThenRetry <==> has_attempt) && (!has_attempt ==> driver == ColdProgressAction::AbortThenReturn(error)) && applied is Commit && refusal == ColdProgressAction::AbortRefusal(Ok(9)) && domain == ColdProgressAction::AbortRefusal(Err(42)) && committed is Applied && retry is Retry && exhausted is CommitUnresolved && unresolved is CommitUnresolved); // checks cold_progress_commit_result with cold_progress_commit_client::check_cold_progress_commit in fenced_timeout::cold_progress_commit::cold_progress_does_not_retry_unresolved_commit_or_refused_writes
}

}
