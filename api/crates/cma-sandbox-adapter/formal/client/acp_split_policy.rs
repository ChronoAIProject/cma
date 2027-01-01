use cma_sandbox_adapter::hosted_acp_split_policy::*;
use vstd::prelude::*;

verus! {

pub fn original_split_route(admitted: bool) {
    let actual = split_storage_required(admitted);
    let owned = split_storage_required(true);
    let legacy = split_storage_required(false);
    assert(actual == admitted && owned && !legacy); // checks split_storage_rule with acp_split_policy::original_split_route in acp_split_policy::preserves_original_split_admission
}

}
