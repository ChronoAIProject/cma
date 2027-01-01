use cma_sandbox_domain::provision::{work_schedule::*, RetirementCredentialRecovery, SandboxWorkLease, RETIREMENT_STOPPED};
use cma_sandbox_domain::SandboxModelError;
use vstd::prelude::*;

verus! {

pub fn check_sandbox_work_reset() {
    let mut ready = "before".to_owned();
    let mut attempts = 3;
    let mut lease = Some(SandboxWorkLease { holder: "worker".to_owned(), fence: 4, expires_at: "z".to_owned() });
    reset_sandbox_work(&mut ready, &mut attempts, &mut lease, "after".to_owned());
    assert(ready@ == "after"@ && attempts == 0 && lease is None); // checks sandbox_work_reset_rule with provision_work_schedule_client::check_sandbox_work_reset in store_cases::sandbox_schedule_reset_and_settlement_preserve_the_record
}

pub fn check_sandbox_work_settlement() {
    let mut recovery = Some(RetirementCredentialRecovery {
        newer_than_ms: 8, expected_scope: [0; 32], previous_token_generation: None,
        authorization_updated: true, admitted: None,
    });
    let mut ready = "before".to_owned();
    let mut attempts = 3;
    let mut lease = None;
    settle_sandbox_work(&mut recovery, &mut ready, &mut attempts, &mut lease, "after".to_owned());
    assert(recovery is None && ready@ == "after"@ && attempts == 0 && lease is None); // checks sandbox_work_settlement_rule with provision_work_schedule_client::check_sandbox_work_settlement in store_cases::sandbox_schedule_reset_and_settlement_preserve_the_record
}

pub fn check_sandbox_work_due() {
    let due = sandbox_work_due(RETIREMENT_STOPPED, &None, RETIREMENT_STOPPED);
    assert(!due); // checks sandbox_work_due_rule with provision_work_schedule_client::check_sandbox_work_due in store_cases::sandbox_work_claim_preserves_due_boundaries_and_refusal_order
}

pub fn check_sandbox_work_owner() {
    let lease = Some(SandboxWorkLease { holder: "worker".to_owned(), fence: 4, expires_at: "z".to_owned() });
    let owned = sandbox_work_owns(&lease, "worker", 4);
    let stale = sandbox_work_owns(&lease, "worker", 3);
    assert(owned && !stale); // checks sandbox_work_owner_rule with provision_work_schedule_client::check_sandbox_work_owner in store_cases::sandbox_work_retry_requires_the_exact_owner_and_fence
}

pub fn check_sandbox_work_claim() {
    let mut lease = None;
    let mut fence = u64::MAX;
    let result = claim_sandbox_work("a", &mut lease, &mut fence, "worker".to_owned(), "a", "a".to_owned());
    assert(result == Err(SandboxModelError::InvalidValue { field: "sandbox.work.lease" }) && lease is None && fence == u64::MAX); // checks sandbox_work_claim_rule with provision_work_schedule_client::check_sandbox_work_claim in store_cases::sandbox_work_claim_preserves_due_boundaries_and_refusal_order
}

pub fn check_sandbox_work_retry() {
    let mut lease = None;
    let mut attempts = u32::MAX;
    let mut ready = "a".to_owned();
    let result = retry_sandbox_work(&mut lease, &mut attempts, &mut ready, "worker", 4, "z".to_owned());
    assert(result == Err(SandboxModelError::InvalidValue { field: "sandbox.work.fence" }) && lease is None && attempts == u32::MAX && ready@ == "a"@); // checks sandbox_work_retry_rule with provision_work_schedule_client::check_sandbox_work_retry in store_cases::sandbox_work_retry_requires_the_exact_owner_and_fence
}

} // verus!
