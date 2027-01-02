use cma_operation_runner::fenced_timeout::{dispatch_current::*, OperationContext};
use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease};
use vstd::prelude::*;

verus! {

pub fn check_current_dispatch<R, T, Ready, Watch, Clock>(
    original: OperationContext, port: R, tracker: T, ready: Ready, watch: Watch, clock: Clock,
    observed: Ghost<ActiveOpLease>, sampled: Ghost<i64>,
)
where Ready: FnOnce(R) -> bool, Watch: FnOnce(T) -> Option<ActiveOpLease>, Clock: FnOnce() -> i64,
requires
    current_dispatch_answers(&original, Some(port), Some(tracker), ready, watch, clock),
    ready.ensures((port,), true),
    watch.ensures((tracker,), Some(observed@)),
    clock.ensures((), sampled@),
    {
        let old = lease_facts(&original.lease);
        let new = lease_facts(&observed@);
        (old.0, old.1, old.2, old.3, old.4, old.6, old.7) == (new.0, new.1, new.2, new.3, new.4, new.6, new.7)
            && sampled@ < new.5
    },
{
    let ghost expected = current_context_with_expiry(original, lease_facts(&observed@).5);
    let current = dispatch_current_context(original, Some(port), Some(tracker), ready, watch, clock);
    assert(current == Some(expected)); // checks current_dispatch_result with dispatch_current_client::check_current_dispatch in dispatch_current::current_dispatch_reads_ports_in_order_and_changes_only_expiry
}

pub fn check_current_unconfigured(original: OperationContext) {
    let ghost expected = original;
    let ready = |_: u8| -> (value: bool) requires false { false };
    let watch = |_: u8| -> (value: Option<ActiveOpLease>) requires false { None };
    let clock = || -> (value: i64) requires false { 0 };
    let current = dispatch_current_context(original, None::<u8>, Some(1u8), ready, watch, clock);
    assert(current == Some(expected));
}

pub fn check_current_watch_refusal<R, T, Ready, Watch, Clock>(
    original: OperationContext, port: R, tracker: T, ready: Ready, watch: Watch, clock: Clock,
)
where Ready: FnOnce(R) -> bool, Watch: FnOnce(T) -> Option<ActiveOpLease>, Clock: FnOnce() -> i64,
requires current_dispatch_answers(&original, Some(port), Some(tracker), ready, watch, clock),
    ready.ensures((port,), true),
    watch.ensures((tracker,), None),
{
    let current = dispatch_current_context(original, Some(port), Some(tracker), ready, watch, clock);
    assert(current is None);
}

proof fn current_dispatch_has_one_answer<R, T, Ready, Watch, Clock>(
    original: OperationContext, renewal: Option<R>, registration: Option<T>,
    ready: Ready, watch: Watch, clock: Clock, first: Option<OperationContext>, second: Option<OperationContext>,
)
where Ready: FnOnce(R) -> bool, Watch: FnOnce(T) -> Option<ActiveOpLease>, Clock: FnOnce() -> i64,
requires current_dispatch_answers(&original, renewal, registration, ready, watch, clock),
    current_dispatch_result(original, renewal, registration, ready, watch, clock, first),
    current_dispatch_result(original, renewal, registration, ready, watch, clock, second),
ensures first == second,
{
    if renewal is Some {
        let port = renewal->0;
        if ready.ensures((port,), true) && registration is Some {
            let tracker = registration->0;
            let observed = choose |value: Option<ActiveOpLease>| watch.ensures((tracker,), value);
            if observed is Some {
                let lease = observed->0;
                if cma_operation_runner::fenced_timeout::sandbox_dispatch_rules::dispatch_current_lease_result(
                    &original.lease, &lease, None,
                    cma_operation_runner::fenced_timeout::sandbox_dispatch_rules::AuthorityDecision::Observe,
                ) {
                    let now = choose |time: i64| clock.ensures((), time);
                    assert(clock.ensures((), now));
                }
            }
        }
    }
}

}
