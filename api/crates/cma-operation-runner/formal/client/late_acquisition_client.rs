use cma_operation_runner::ownership::{late_acquisition_readback_matches, OwnerIdentity};
use vstd::prelude::*;

verus! {

pub fn check_late_acquisition_readback_matches() {
    let owner = OwnerIdentity { agent_id: "agent", instance_id: "peer", epoch: 7, protocol: 1 };
    let equal = late_acquisition_readback_matches((owner, 100), Some((owner, 100)));
    assert(equal); // checks late_acquisition_readback_result with check_late_acquisition_readback_matches in ownership::late_acquisition_readback_keeps_exact_owner_and_minimum_expiry
    let shortened = late_acquisition_readback_matches((owner, 100), Some((owner, 99)));
    let stranger = OwnerIdentity { epoch: 8, ..owner };
    let replacement = late_acquisition_readback_matches((owner, 100), Some((stranger, 101)));
    let absent = late_acquisition_readback_matches((owner, 100), None);
    assert(!shortened && !replacement && !absent);
}

}
