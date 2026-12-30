use cma_sandbox_domain::lease::{lease_facts, lease_renews_rule};

verus! {

pub open spec fn control_retry_custody_result(
    stored_fence: u64,
    observed: Option<&ActiveOpLease>,
    admitted: &ActiveOpLease,
    result: ControlRetryCustody<'_>,
) -> bool {
    let admitted_fence = lease_facts(admitted).2;
    match result {
        ControlRetryCustody::StaleFence => stored_fence > admitted_fence,
        ControlRetryCustody::Superseded => stored_fence <= admitted_fence && match observed {
            None => true,
            Some(lease) => lease_renews_rule(admitted, lease, false),
        },
        ControlRetryCustody::CheckClaim(lease) => stored_fence <= admitted_fence
            && observed == Some(lease) && lease_renews_rule(admitted, lease, true),
    }
}

}
