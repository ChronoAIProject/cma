use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_ops::lifecycle_parent_progress::{
    lifecycle_claim_wait, lifecycle_parent_progress, ParentProgress,
};
use vstd::prelude::*;

verus! {

pub fn check_lifecycle_claim_wait_rule() {
    let empty = lifecycle_claim_wait(0);
    let shorter = lifecycle_claim_wait(179_999_999_999);
    let exact = lifecycle_claim_wait(180_000_000_000);
    let longer = lifecycle_claim_wait(180_000_000_001);
    let ghost bounded = empty == 0 && shorter == 179_999_999_999 && exact == 180_000_000_000
        && longer == 180_000_000_000;
    assert(bounded); // checks lifecycle_claim_wait_rule with check_lifecycle_claim_wait_rule in lifecycle_readiness::parent_wait_claim_caps_only_the_longer_budgets
}

pub fn check_lifecycle_parent_progress_rule() {
    let unseen = ParentProgress { sandbox: false, credential: false };
    let key_reported = ParentProgress { sandbox: false, credential: true };
    let runtime = lifecycle_parent_progress(unseen, SandboxStatus::Provisioning, true, false);
    let key = lifecycle_parent_progress(unseen, SandboxStatus::Provisioning, false, true);
    let active = lifecycle_parent_progress(key_reported, SandboxStatus::Active, false, false);
    let absent = lifecycle_parent_progress(unseen, SandboxStatus::Provisioning, false, false);
    let ghost exact = runtime.sandbox && !runtime.credential && !key.sandbox && key.credential
        && active.sandbox && !active.credential && !absent.sandbox && !absent.credential;
    assert(exact); // checks lifecycle_parent_progress_rule with check_lifecycle_parent_progress_rule in lifecycle_readiness::parent_progress_qualifies_each_original_observation
}

}
