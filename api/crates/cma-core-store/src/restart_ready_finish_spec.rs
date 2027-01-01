// The exact parents of a restarted Agent that becomes ready.

verus! {

#[verifier::prophetic]
pub open spec fn restart_finish_rule<F: FnOnce() -> bool>(guards: &RestartReadyGuards, runtime: F, held: bool) -> bool {
    if guards.parent && guards.checkout {
        runtime.ensures((), held)
    } else {
        !held
    }
}

// The comparison of the runtime has one answer.
#[verifier::prophetic]
pub open spec fn single_runtime_answer<F: FnOnce() -> bool>(answer: F) -> bool {
    !(answer.ensures((), true) && answer.ensures((), false))
}

}
