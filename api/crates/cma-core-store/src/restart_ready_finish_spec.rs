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

}
