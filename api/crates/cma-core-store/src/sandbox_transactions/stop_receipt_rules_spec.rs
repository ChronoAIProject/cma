// The exact choices for the receipt and the settlement of a Stop.

verus! {

#[verifier::prophetic]
pub open spec fn stop_receipt_kept_rule<F: FnOnce() -> bool, G: FnOnce() -> Option<u64>>(
    operation: StopOperation,
    runtime: StoppedRuntime<'_>,
    reply: F,
    completed_at: G,
    kept: bool,
) -> bool {
    let executing = operation.kind is StopAgent && operation.phase is Executing;
    let complete = runtime.generation != 0 && runtime.boot@.len() > 0 && runtime.home@.len() > 0;
    if kept {
        &&& executing
        &&& complete
        &&& reply.ensures((), true)
        &&& exists |at: Option<u64>| #[trigger] completed_at.ensures((), at) && at is Some
    } else {
        !executing || !complete || reply.ensures((), false) || completed_at.ensures((), None)
    }
}

#[verifier::prophetic]
pub open spec fn stop_answered_rule<F: FnOnce() -> bool, G: FnOnce() -> Option<u64>>(
    reply: F,
    completed_at: G,
    answered: bool,
) -> bool {
    if answered {
        &&& reply.ensures((), true)
        &&& exists |at: Option<u64>| #[trigger] completed_at.ensures((), at) && at is Some
    } else {
        reply.ensures((), false) || completed_at.ensures((), None)
    }
}

#[verifier::prophetic]
pub open spec fn stop_parents_kept_rule<F: FnOnce() -> bool>(
    same_agent: bool,
    current: StopParentRevisions,
    observed: StopParentRevisions,
    runtime: F,
    kept: bool,
) -> bool {
    if same_agent && current == observed {
        runtime.ensures((), kept)
    } else {
        !kept
    }
}

// A question about the Stop has one answer.
#[verifier::prophetic]
pub open spec fn single_stop_answer<F: FnOnce() -> bool>(answer: F) -> bool {
    !(answer.ensures((), true) && answer.ensures((), false))
}

}
