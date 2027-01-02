//! Snapshot retry and acknowledgement decisions for the admission history reader.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admission_history_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HistoryStartResult<Error> {
    Started,
    Transient,
    Failed(Error),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HistoryStartPlan<Error> {
    Read,
    Retry,
    Refuse(Error),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures admission_history_start_rule(start, plan)))]
pub fn admission_history_start<Error>(start: HistoryStartResult<Error>) -> HistoryStartPlan<Error> {
    match start {
        HistoryStartResult::Started => HistoryStartPlan::Read,
        HistoryStartResult::Transient => HistoryStartPlan::Retry,
        HistoryStartResult::Failed(error) => HistoryStartPlan::Refuse(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HistoryReadResult<Read, Census, Driver, Record> {
    Complete(Read),
    CensusFailed(Census),
    TransientDriver,
    DriverFailed(Driver),
    InvalidRecord(Record),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HistoryReadPlan<Read, Census, Driver, Record> {
    Commit(Read),
    AbortAndRefresh(Census),
    AbortAndRetry,
    AbortAndRefuseDriver(Driver),
    AbortAndRefuseRecord(Record),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures admission_history_read_rule(result, plan)))]
pub fn admission_history_read<Read, Census, Driver, Record>(
    result: HistoryReadResult<Read, Census, Driver, Record>,
) -> HistoryReadPlan<Read, Census, Driver, Record> {
    match result {
        HistoryReadResult::Complete(read) => HistoryReadPlan::Commit(read),
        HistoryReadResult::CensusFailed(error) => HistoryReadPlan::AbortAndRefresh(error),
        HistoryReadResult::TransientDriver => HistoryReadPlan::AbortAndRetry,
        HistoryReadResult::DriverFailed(error) => HistoryReadPlan::AbortAndRefuseDriver(error),
        HistoryReadResult::InvalidRecord(error) => HistoryReadPlan::AbortAndRefuseRecord(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(status => ensures admission_history_census_rule(refreshed, unavailable, status)))]
pub fn admission_history_census<State>(refreshed: Result<(), State>, unavailable: State) -> State {
    match refreshed {
        Ok(()) => unavailable,
        Err(status) => status,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HistoryCommitResult<Error> {
    Acknowledged,
    Retry,
    Unknown(Error),
    Failed(Error),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HistoryCommitPlan<Error, Measurement> {
    Return,
    ReportDriftAndReturn(Measurement),
    Retry,
    Refuse(Error),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures admission_history_commit_rule(result, verified, plan)))]
pub fn admission_history_commit<Error, Measurement>(
    result: HistoryCommitResult<Error>,
    verified: Option<Measurement>,
) -> HistoryCommitPlan<Error, Measurement> {
    match result {
        HistoryCommitResult::Acknowledged => match verified {
            Some(measurement) => HistoryCommitPlan::ReportDriftAndReturn(measurement),
            None => HistoryCommitPlan::Return,
        },
        HistoryCommitResult::Retry => HistoryCommitPlan::Retry,
        HistoryCommitResult::Unknown(error) | HistoryCommitResult::Failed(error) => HistoryCommitPlan::Refuse(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(digits => ensures
    admission_history_digits_rule(revision, width, digits@),
    decreases width
))]
pub fn admission_history_digits(revision: u64, width: u8) -> Vec<u8> {
    if width == 0 {
        return Vec::new();
    }
    let mut digits = admission_history_digits(revision / 10, width - 1);
    digits.push(b'0' + (revision % 10) as u8);
    digits
}
