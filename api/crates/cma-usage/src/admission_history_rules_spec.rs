verus! {

pub open spec fn admission_history_start_rule<Error>(
    start: HistoryStartResult<Error>, plan: HistoryStartPlan<Error>,
) -> bool {
    match plan {
        HistoryStartPlan::Read => start is Started,
        HistoryStartPlan::Retry => start is Transient,
        HistoryStartPlan::Refuse(error) => start matches HistoryStartResult::Failed(actual) && error == actual,
    }
}

pub open spec fn admission_history_read_rule<Read, Census, Driver, Record>(
    result: HistoryReadResult<Read, Census, Driver, Record>,
    plan: HistoryReadPlan<Read, Census, Driver, Record>,
) -> bool {
    match plan {
        HistoryReadPlan::Commit(read) => result matches HistoryReadResult::Complete(actual) && read == actual,
        HistoryReadPlan::AbortAndRefresh(error) => result matches HistoryReadResult::CensusFailed(actual) && error == actual,
        HistoryReadPlan::AbortAndRetry => result is TransientDriver,
        HistoryReadPlan::AbortAndRefuseDriver(error) => result matches HistoryReadResult::DriverFailed(actual) && error == actual,
        HistoryReadPlan::AbortAndRefuseRecord(error) => result matches HistoryReadResult::InvalidRecord(actual) && error == actual,
    }
}

pub open spec fn admission_history_census_rule<State>(
    refreshed: Result<(), State>, unavailable: State, status: State,
) -> bool {
    match refreshed {
        Ok(()) => status == unavailable,
        Err(observed) => status == observed,
    }
}

pub open spec fn admission_history_commit_rule<Error, Measurement>(
    result: HistoryCommitResult<Error>, verified: Option<Measurement>,
    plan: HistoryCommitPlan<Error, Measurement>,
) -> bool {
    match plan {
        HistoryCommitPlan::Return => result is Acknowledged && verified.is_none(),
        HistoryCommitPlan::ReportDriftAndReturn(measurement) => result is Acknowledged && verified == Some(measurement),
        HistoryCommitPlan::Retry => result is Retry,
        HistoryCommitPlan::Refuse(error) =>
            (result matches HistoryCommitResult::Unknown(original) && error == original)
            || (result matches HistoryCommitResult::Failed(original) && error == original),
    }
}

pub open spec fn history_decimal_digits(revision: int, width: nat) -> Seq<u8>
    decreases width
{
    if width == 0 {
        Seq::empty()
    } else {
        history_decimal_digits(revision / 10, (width - 1) as nat)
            .push((48 + revision % 10) as u8)
    }
}

pub open spec fn admission_history_digits_rule(revision: u64, width: u8, digits: Seq<u8>) -> bool {
    digits == history_decimal_digits(revision as int, width as nat)
}

}
