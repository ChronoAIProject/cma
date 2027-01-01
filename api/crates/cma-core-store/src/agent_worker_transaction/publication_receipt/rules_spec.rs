verus! {

pub open spec fn work_receipt_agent_rule(adopted: bool, same: bool, confirmed: bool) -> bool {
    confirmed == (adopted || same)
}

pub open spec fn work_receipt_worktree_rule<T>(adopted: bool, worktree: Option<T>, compared: Option<T>) -> bool {
    compared == if adopted { None::<T> } else { worktree }
}

pub open spec fn work_receipt_tail_rule(tail: Option<u64>, last: u64, reaches: bool) -> bool {
    reaches == (tail is None || tail == Some(last))
}

pub open spec fn work_receipt_record_rule(agent: bool, logs: bool, same: bool) -> bool {
    same == (agent && logs)
}

#[verifier::prophetic]
pub open spec fn work_receipt_step_rule<'a, E, F: Fn(&'a E, &'a E) -> bool>(
    first: Option<u64>, seq: u64, entry: &'a E, expected: Option<&'a E>, equal: F, step: PublishedStep,
) -> bool {
    let reached = first is Some && first->0 <= seq;
    match step {
        PublishedStep::Earlier => !reached,
        PublishedStep::Published => reached && expected is Some && equal.ensures((entry, expected->0), true),
        PublishedStep::Changed => reached && (expected is Some ==> equal.ensures((entry, expected->0), false)),
    }
}

pub open spec fn work_receipt_log_rule(read: usize, published: usize, whole: bool) -> bool {
    whole == (read == published)
}

pub open spec fn work_receipt_event_rule(published: bool, stored: bool, confirmed: bool) -> bool {
    confirmed == (published ==> stored)
}

} // verus!
