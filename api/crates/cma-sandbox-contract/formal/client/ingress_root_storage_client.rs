use cma_sandbox_contract::ingress_budget::root_storage::{Bootstrap, ingress_root_storage_bytes};
use vstd::prelude::*;

verus! {

pub fn check_ingress_root_storage() {
    let root = Bootstrap::checked(96, 48, 64);
    assert(root is Some && ingress_root_storage_bytes(&root->0) == 208); // checks ingress_root_storage_rule with ingress_root_storage_client::check_ingress_root_storage in ingress_root_storage::bootstrap_charges_each_layout_and_refuses_overflow
    let overflow = Bootstrap::checked(usize::MAX, 0, 1);
    assert(overflow is None);
}

}
