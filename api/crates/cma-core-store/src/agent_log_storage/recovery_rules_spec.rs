use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn recovery_head_first_read(head: u64, quarantined: bool, plan: FirstRead) -> bool {
    &&& (plan is Refuse) <==> quarantined
    &&& (plan is LookForSuccessor) <==> (!quarantined && head == 0)
    &&& (plan is ReadTail) <==> (!quarantined && head > 0)
    &&& (plan matches FirstRead::ReadTail(sequence) ==> sequence == head)
}

pub open spec fn recovery_head_successor_bound(
    agent: &str, head: u64, tail: Tail<'_>, bound: Option<i64>,
) -> bool {
    &&& (bound is Some) <==> (agent@ == tail.agent@ && head == tail.sequence
        && !tail.quarantined && 1 <= head as int <= i64::MAX as int)
    &&& (bound matches Some(sequence) ==> sequence as int == head as int)
}

pub open spec fn recovery_head_confirmation<R>(successor: Option<&R>, confirmed: bool) -> bool {
    confirmed <==> (successor is None)
}

pub open spec fn recovery_tail_read_result<T, E>(
    observed: &Option<Result<T, E>>, read: &Result<Option<T>, E>,
) -> bool {
    match observed {
        None => *read == Ok(None),
        Some(Ok(entry)) => *read == Ok(Some(*entry)),
        Some(Err(error)) => *read == Err(*error),
    }
}

}
