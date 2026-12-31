verus! {

pub open spec fn renewal_failure_result(end: RenewalEnd, cause: Option<&'static str>) -> bool {
    &&& (cause is None <==> end is Leased)
    &&& (end is Stale ==> cause->Some_0@ == "stale"@)
    &&& (end is Incompatible ==> cause->Some_0@ == "incompatible_protocol"@)
    &&& (end is Invalid ==> cause->Some_0@ == "invalid_record"@)
    &&& (end is Unadmitted || end is Unavailable ==> cause->Some_0@ == "store_unavailable"@)
    &&& (end is Elapsed ==> cause->Some_0@ == "transaction_deadline"@)
}

pub open spec fn terminal_statuses_result(resource: LifecycleResource, statuses: TerminalStatuses) -> bool {
    statuses is Delivery <==> resource is Outbox
}

pub open spec fn command_size_result(bytes: usize, longest: usize, fits: bool) -> bool {
    fits <==> bytes <= longest
}

pub open spec fn ordered_readback_result(members: u64, operation_time: Option<u32>, ordered: bool) -> bool {
    ordered <==> members == 1 && operation_time is Some
}

pub open spec fn batch_member_result(
    member: &str, token_member: &str, repeated: bool, joins: bool,
) -> bool {
    joins <==> !repeated && token_member@ == member@
}

pub open spec fn renewal_window_result(caller_ns: Option<u128>, window: RenewalWindow) -> bool {
    let longest = STORE_DEADLINE_MS as int * 1_000_000;
    &&& (caller_ns is None ==> window.total_ns == longest)
    &&& (caller_ns matches Some(caller) ==> window.total_ns == if caller < longest { caller as int } else { longest })
    &&& (window.admission_ns == if caller_ns is None { window.total_ns as int } else { window.total_ns - window.total_ns as int / 4 })
}

pub open spec fn complete_batch_result(
    found: u64, unchanged: usize, named: usize, complete: bool,
) -> bool {
    complete <==> found == named && unchanged == named
}

pub open spec fn lifecycle_answer_result<E>(
    end: AttemptEnd<E>, matched: u64, live: usize, captured: usize, answer: LifecycleAnswer<E>,
) -> bool {
    let whole = matched == captured && live == captured;
    &&& (end is Committed && whole ==> answer is AllRenewed)
    &&& (end is Committed && !whole ==> answer == LifecycleAnswer::<E>::ReadBack(CommitProof::Confirmed))
    &&& (end is Unknown ==> answer == LifecycleAnswer::<E>::ReadBack(CommitProof::Unknown))
    &&& (end matches AttemptEnd::KnownAbort(error) ==> answer == LifecycleAnswer::Repeat(error))
    &&& (end matches AttemptEnd::Failed(error) ==> answer == LifecycleAnswer::Unavailable(error))
}

pub open spec fn lifecycle_readback_result(proof: CommitProof, confirmed: usize, unproved: bool) -> bool {
    unproved <==> proof is Unknown && confirmed == 0
}

pub open spec fn retry_delay_result(delay_ms: u64, longest_ms: u64, next: u64) -> bool {
    next == if delay_ms * 2 < longest_ms { delay_ms * 2 } else { longest_ms as int }
}

pub open spec fn lease_end_result(now_ms: i64, lease_ms: u64, end: Option<i64>) -> bool {
    &&& (end is Some <==> lease_ms <= i64::MAX && now_ms + lease_ms <= i64::MAX)
    &&& (end matches Some(end) ==> end == now_ms + lease_ms)
}

}
