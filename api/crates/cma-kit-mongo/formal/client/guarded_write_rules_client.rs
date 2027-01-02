use cma_kit_mongo::guarded_write_rules::{
    lifecycle_preemption, lifecycle_write_fence, lifecycle_write_filter, LifecycleFenceRead,
    LifecycleLeasePredicate,
};
use vstd::prelude::*;

verus! {

pub fn lifecycle_filter(id: &str, status: &str, terminal: [&str; 3]) {
    let fenced = lifecycle_write_filter(id, status, terminal, Some(12), Some(19u64));
    let vacant = lifecycle_write_filter::<u64>(id, status, terminal, None, None);
    assert(fenced.id@ == id@ && fenced.status@ == status@ && fenced.nonterminal@ == terminal@ && fenced.additional == Some(19u64) && fenced.status_type@ == "string"@ && (fenced.lease matches LifecycleLeasePredicate::Exact { fence, scalar_types } && fence == 12 && scalar_types@[0]@ == "int"@ && scalar_types@[1]@ == "long"@) && vacant.additional is None && (vacant.lease matches LifecycleLeasePredicate::Vacant { envelope_types } && envelope_types@[0]@ == "missing"@ && envelope_types@[1]@ == "null"@)); // checks lifecycle_write_filter_result with guarded_write_rules_client::lifecycle_filter in guarded_write_rules::lifecycle_filter_preserves_status_lease_and_caller_constraints
}

pub fn lifecycle_fence() {
    let absent = lifecycle_write_fence(None, Some(12));
    let vacant = lifecycle_write_fence(Some(None), Some(12));
    let stale = lifecycle_write_fence(Some(Some(13)), Some(12));
    let missing_expected = lifecycle_write_fence(Some(Some(12)), None);
    let current = lifecycle_write_fence(Some(Some(12)), Some(12));
    assert(absent is Superseded && vacant is Superseded && stale is Stale && missing_expected is Stale && current is Current); // checks lifecycle_write_fence_result with guarded_write_rules_client::lifecycle_fence in guarded_write_rules::fence_read_distinguishes_a_later_writer_from_absent_custody
}

pub fn lifecycle_cas() {
    let first = lifecycle_preemption(None, false);
    let next = lifecycle_preemption(Some(12), true);
    let limit = lifecycle_preemption(Some(i64::MAX), false);
    assert(limit is None && (first matches Some(plan) && plan.current is None && plan.next == 1 && plan.create_set) && (next matches Some(plan) && plan.current == Some(12i64) && plan.next == 13 && !plan.create_set)); // checks lifecycle_preemption_result with guarded_write_rules_client::lifecycle_cas in guarded_write_rules::preemption_increments_the_exact_predecessor_once
}

}
