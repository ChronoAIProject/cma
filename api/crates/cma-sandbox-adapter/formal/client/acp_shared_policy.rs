use cma_sandbox_adapter::hosted_acp_shared_policy::*;
use vstd::prelude::*;

verus! {

pub fn belongs(admitted: bool, observed: Option<bool>) {
    let actual = shared_owner_belongs(admitted, observed);
    let legacy = shared_owner_belongs(false,Some(true));
    let foreign = shared_owner_belongs(true,Some(false));
    let exact = shared_owner_belongs(true,Some(true));
    assert(actual == (admitted && observed == Some(true)) && !legacy && !foreign && exact); // checks shared_owner_belongs_rule with acp_shared_policy::belongs in acp_shared_policy::owner_identity_and_requested_bytes_preserve_variant
}

pub fn identity(left: bool, right: bool, pointer: Option<bool>) {
    let actual = shared_owner_same(left,right,pointer);
    let legacy = shared_owner_same(false,false,Some(true));
    let admitted = shared_owner_same(true,true,Some(true));
    let mixed = shared_owner_same(true,false,Some(true));
    let foreign = shared_owner_same(true,true,Some(false));
    assert(actual == (left == right && pointer == Some(true)) && legacy && admitted && !mixed && !foreign); // checks shared_owner_identity_rule with acp_shared_policy::identity in acp_shared_policy::owner_identity_and_requested_bytes_preserve_variant
}

pub fn bytes(admitted: bool, requested: usize) {
    let actual = shared_owner_bytes(admitted,requested);
    let legacy = shared_owner_bytes(false,512);
    let owned = shared_owner_bytes(true,512);
    assert(actual == (if admitted { requested } else { 0 }) && legacy == 0 && owned == 512); // checks shared_owner_bytes_rule with acp_shared_policy::bytes in acp_shared_policy::owner_identity_and_requested_bytes_preserve_variant
}

}
