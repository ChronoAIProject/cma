verus! {

pub open spec fn same_retry_failure(expected: RetryFailure<'_>, observed: RetryFailure<'_>) -> bool {
    &&& expected.agent@ == observed.agent@
    &&& expected.sequence == observed.sequence
    &&& expected.kind as u8 == observed.kind as u8
    &&& expected.operation@ == observed.operation@
    &&& expected.origin == observed.origin
    &&& expected.class@ == observed.class@
}

pub open spec fn control_retry_log_result(
    failure: RetryFailure<'_>,
    observed: Option<RetryFailure<'_>>,
    result: RetryLogPlan,
) -> bool {
    let repeated = observed matches Some(previous) && same_retry_failure(failure, previous);
    let ledger = failure.class@ == "agent_runtime_ledger_hold"@;
    let startup = failure.class@ == "agent_runtime_startup_hold"@;
    match result {
        RetryLogPlan::KeepHistory => repeated,
        RetryLogPlan::SequenceExhausted => !repeated && failure.sequence == u64::MAX,
        RetryLogPlan::Append { sequence, detail } =>
            !repeated && sequence as int == failure.sequence as int + 1
            && (detail is LedgerHold <==> ledger)
            && (detail is StartupHold <==> startup)
            && (detail is ReceiverRefused <==> !ledger && !startup),
    }
}

pub open spec fn control_retry_capacity_result<T>(
    retained: bool,
    tail_sequence: u64,
    first: Option<T>,
    result: RetryCapacityPlan<T>,
) -> bool {
    match result {
        RetryCapacityPlan::RestoreTail(sequence) => retained && sequence == tail_sequence,
        RetryCapacityPlan::UseFirst(entry) => !retained && first == Some(entry),
        RetryCapacityPlan::Keep => !retained && first is None,
    }
}

pub open spec fn control_retry_digest_read_result<T, R, H>(
    operation: &str,
    origin: u64,
    sequence: u64,
    tail: Option<T>,
    row: Option<RetainedRetryReceipt<'_, R>>,
    integrity: Option<H>,
    result: RetryDigestRead<T, R, H>,
) -> bool {
    let has_receipt = tail is Some && row is Some && integrity is Some;
    let signed_sequence = sequence <= i64::MAX as u64;
    let exact = row matches Some(receipt)
        && (receipt.operation matches Some(id) && id@ == operation@)
        && (match receipt.origin {
            Some(stored) => origin as int == stored as int,
            None => origin > i64::MAX as u64,
        })
        && (receipt.sequence matches Some(stored) && sequence as int == stored as int);
    match result {
        RetryDigestRead::DoesNotMatch => !has_receipt || (signed_sequence && !exact),
        RetryDigestRead::SequenceCorrupt => has_receipt && !signed_sequence,
        RetryDigestRead::Compare { tail: observed, row: receipt, integrity: authority } =>
            signed_sequence && exact && tail == Some(observed) && integrity == Some(authority)
            && (row matches Some(actual) && actual.row == receipt),
    }
}

}
