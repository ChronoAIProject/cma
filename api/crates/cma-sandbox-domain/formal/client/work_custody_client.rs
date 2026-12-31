use cma_sandbox_domain::agent_work::{
    ordinary_work_assignment, ordinary_work_retry, retained_operation_fence,
};
use cma_sandbox_domain::{lease::ActiveOpLease, SandboxModelError};
use vstd::prelude::*;

verus! {

pub fn check_retained_operation_fence(lease: ActiveOpLease) {
    let ghost original = lease;
    let (fence, retained) = retained_operation_fence(u64::MAX, Some(lease));
    assert(fence == u64::MAX && retained == Some(original)); // checks retained_operation_fence_rule with work_custody_client::check_retained_operation_fence in ordinary_work_facts::operation_hydration_keeps_exact_record_and_monotone_fence
}

pub fn check_ordinary_assignment(holder: String, expires: String) {
    let ghost original_holder = holder@;
    let ghost original_expires = expires@;
    let issued = ordinary_work_assignment(5, holder, expires);
    assert(match issued { // checks ordinary_assignment_rule with work_custody_client::check_ordinary_assignment in ordinary_work_facts::skill_claim_reserves_next_fence_before_writing
        Some((fence, next, holder, expires)) =>
            fence == 5 && next == 6 && holder@ == original_holder && expires@ == original_expires,
        None => false,
    });
}

pub fn check_ordinary_retry(holder: &str, ready: String) {
    let retry = ordinary_work_retry(
        Some((holder, 6)), holder, 7, u32::MAX, ready, "work.fence", "work.attempts",
    );
    assert(retry == Err(SandboxModelError::InvalidValue { field: "work.fence" })); // checks ordinary_retry_rule with work_custody_client::check_ordinary_retry in ordinary_work_facts::retry_preserves_refusal_order_and_other_work
}

}
