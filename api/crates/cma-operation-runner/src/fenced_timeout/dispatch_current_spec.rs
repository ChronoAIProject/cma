use super::sandbox_dispatch_rules::dispatch_current_lease_result;
use cma_sandbox_domain::lease::{lease_facts, lease_with_current_expiry};

verus! {

#[verifier::prophetic]
pub open spec fn current_dispatch_answers<R, T, Ready, Watch, Clock>(
    original: &OperationContext, renewal: Option<R>, registration: Option<T>,
    ready: Ready, watch: Watch, clock: Clock,
) -> bool
where Ready: FnOnce(R) -> bool, Watch: FnOnce(T) -> Option<ActiveOpLease>, Clock: FnOnce() -> i64
{
    match renewal {
        None => renewal is None,
        Some(port) => {
            &&& ready.requires((port,))
            &&& (ready.ensures((port,), true) || ready.ensures((port,), false))
            &&& !(ready.ensures((port,), true) && ready.ensures((port,), false))
            &&& (ready.ensures((port,), true) ==> match registration {
                None => registration is None,
                Some(tracker) => {
                    &&& watch.requires((tracker,))
                    &&& exists |observed: Option<ActiveOpLease>| #[trigger] watch.ensures((tracker,), observed)
                    &&& forall |a: Option<ActiveOpLease>, b: Option<ActiveOpLease>|
                        #[trigger] watch.ensures((tracker,), a) && #[trigger] watch.ensures((tracker,), b) ==> a == b
                    &&& forall |observed: ActiveOpLease|
                        #[trigger] watch.ensures((tracker,), Some(observed))
                        && dispatch_current_lease_result(&original.lease, &observed, None, AuthorityDecision::Observe) ==> {
                            &&& clock.requires(())
                            &&& exists |now: i64| #[trigger] clock.ensures((), now)
                            &&& forall |a: i64, b: i64|
                                #[trigger] clock.ensures((), a) && #[trigger] clock.ensures((), b) ==> a == b
                        }
                },
            })
        },
    }
}

pub open spec fn current_context_with_expiry(original: OperationContext, expiry: i64) -> OperationContext {
    OperationContext { lease: lease_with_current_expiry(original.lease, expiry), ..original }
}

#[verifier::prophetic]
pub open spec fn current_dispatch_result<R, T, Ready, Watch, Clock>(
    original: OperationContext, renewal: Option<R>, registration: Option<T>,
    ready: Ready, watch: Watch, clock: Clock, result: Option<OperationContext>,
) -> bool
where Ready: FnOnce(R) -> bool, Watch: FnOnce(T) -> Option<ActiveOpLease>, Clock: FnOnce() -> i64
{
    match renewal {
        None => result == Some(original),
        Some(port) => {
            &&& (ready.ensures((port,), false) ==> result is None)
            &&& (ready.ensures((port,), true) ==> match registration {
                None => result is None,
                Some(tracker) =>
                    forall |watched: Option<ActiveOpLease>| #[trigger] watch.ensures((tracker,), watched) ==> match watched {
                        None => result is None,
                        Some(observed) => {
                            let exact = dispatch_current_lease_result(&original.lease, &observed, None, AuthorityDecision::Observe);
                            &&& (!exact ==> result is None)
                            &&& (exact ==> forall |sampled: i64| #[trigger] clock.ensures((), sampled) ==> {
                                if dispatch_current_lease_result(&original.lease, &observed, Some(sampled), AuthorityDecision::Authorize) {
                                    result == Some(current_context_with_expiry(original, lease_facts(&observed).5))
                                } else {
                                    result is None
                                }
                            })
                        },
                    },
            })
        },
    }
}

}
