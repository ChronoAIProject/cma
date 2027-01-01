use cma_core_store::outbox_authority_storage::rules::*;
use vstd::prelude::*;

verus! {

pub fn check_sole_evidence_rule() {
    let none: Option<u8> = None;
    let first = sole_evidence(&none, 17u64);
    assert(first == Some(17u64));
    let second = sole_evidence(&Some(1u8), 23u64);
    assert(second is None); // checks sole_evidence_rule with outbox_authority_storage_client::check_sole_evidence_rule in outbox_authority_storage::a_second_cleanup_plan_refuses_before_it_is_read
}

}
