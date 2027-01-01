use cma_sandbox_adapter::update_capture_policy::*;
use vstd::prelude::*;

verus! {

#[verifier::prophetic]
/// The same inputs have one answer.
proof fn hosted_relay_trace_target_has_one_answer<O, C, Call1: FnOnce() -> Option<C>>(
    observer: Option<O>, correlation: Call1, one: Option<(O, C)>, other: Option<(O, C)>,
)
    requires
        observer is Some ==> correlation.requires(()) && hosted_relay_correlation_unique(correlation),
        hosted_relay_trace_rule(observer, correlation, one),
        hosted_relay_trace_rule(observer, correlation, other),
    ensures
        one == other,
{
}

}
