use cma_sandbox_domain::quota::{effective_quota, SandboxQuotaOverride};
use vstd::prelude::*;

verus! {
pub fn check_quota() {
    let lowered = effective_quota(10, Some(30), Some(20));
    assert(lowered == 20); // checks quota_rule with quota_client::check_quota in owner_override_precedes_default_and_is_capped
    let selected = effective_quota(10, Some(30), None);
    assert(selected == 30);
    let inherited = effective_quota(10, None, None);
    assert(inherited == 10);
}

pub fn check_stored_quota() {
    let quota = SandboxQuotaOverride { revision: 9, limit: Some(30) };
    let capped = quota.effective_limit(10, Some(20));
    assert(capped == 20); // checks stored_quota_rule with quota_client::check_stored_quota in owner_override_precedes_default_and_is_capped
    let selected = quota.effective_limit(10, Some(40));
    assert(selected == 30);
    let missing = SandboxQuotaOverride { revision: 19, limit: None };
    let inherited = missing.effective_limit(10, Some(40));
    assert(inherited == 10);
    let disabled = SandboxQuotaOverride { revision: 4, limit: Some(0) };
    let stopped = disabled.effective_limit(10, Some(40));
    assert(stopped == 0);
}
}
