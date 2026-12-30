use cma_operation_runner::fenced_timeout::control_retry_custody::{
    control_retry_custody, ControlRetryCustody,
};
use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease, MajorOpKind};
use vstd::prelude::*;

verus! {

pub fn receiver_retry_requires_the_exact_current_custody(
    stored_fence: u64,
    observed: Option<&ActiveOpLease>,
    admitted: &ActiveOpLease,
    op: String,
    owner: String,
)
    requires op@ == "stop"@, owner@ == "worker"@,
{
    let decision = control_retry_custody(stored_fence, observed, admitted);
    let ghost old = lease_facts(admitted);
    let ghost eligible = match observed {
        None => false,
        Some(lease) => {
            let new = lease_facts(lease);
            new.0 == old.0 && new.1 == old.1 && new.2 == old.2 && new.3 == old.3
                && new.4 == old.4 && new.5 >= old.5 && new.6 == old.6 && new.7 == old.7
        },
    };
    let ghost exact = match &decision {
        ControlRetryCustody::CheckClaim(lease) => observed == Some(*lease),
        _ => true,
    };
    proof {
        reveal_strlit("stop");
        reveal_strlit("worker");
    }
    let original = ActiveOpLease::successor(None, op, MajorOpKind::StopAgent, owner, 1_000);
    assert(original is Some);
    let Some(lease) = original else { return; };
    let equal = control_retry_custody(1, Some(&lease), &lease);
    let missing = control_retry_custody(1, None, &lease);
    let newer_without_lease = control_retry_custody(2, None, &lease);
    let ghost strict_fence = (decision is StaleFence) == (stored_fence > old.2);
    let ghost eligible_lease = (decision is CheckClaim) == (stored_fence <= old.2 && eligible);
    let ghost equality = equal matches ControlRetryCustody::CheckClaim(kept) && kept == &lease;
    assert(strict_fence && eligible_lease && exact && equality && missing is Superseded && newer_without_lease is StaleFence); // checks control_retry_custody_result with control_retry_custody_client::receiver_retry_requires_the_exact_current_custody in fenced_timeout::delete_agent::receiver_retry_uses_the_exact_renewal_and_orders_the_fence_refusal_first
}

}
