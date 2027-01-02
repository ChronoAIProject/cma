// The exact parents that answered a Stop.

verus! {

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
