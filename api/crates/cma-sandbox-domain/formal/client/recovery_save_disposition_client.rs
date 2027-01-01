use cma_sandbox_domain::recovery_save_disposition::{recovery_attempt_preserved, recovery_save_disposition};
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

pub fn check_recovery_save_disposition(status: SandboxStatus, has_recovery: bool) {
    let result = recovery_save_disposition(status, has_recovery);
    assert(result is Retiring ==> !has_recovery); // checks recovery_save_disposition_rule with recovery_save_disposition_client::check_recovery_save_disposition in recovery_save_disposition::only_retiring_or_retired_without_recovery_can_drop_custody
    assert(result is Retiring ==> status is Retiring || status is Retired);
    let retiring = recovery_save_disposition(SandboxStatus::Retiring, false);
    let retained = recovery_save_disposition(SandboxStatus::Retired, true);
    let active = recovery_save_disposition(SandboxStatus::Active, false);
    assert(retiring is Retiring && retained is Preserve && active is Preserve);
}

pub fn check_recovery_attempt_preserved(current: bool, next: bool) {
    let equal = recovery_attempt_preserved(current, next);
    assert(equal ==> current == next); // checks recovery_attempt_equality_rule with recovery_save_disposition_client::check_recovery_attempt_preserved in recovery_save_disposition::ordinary_saves_require_the_exact_attempt_bit
    let retained = recovery_attempt_preserved(true, true);
    let cleared = recovery_attempt_preserved(true, false);
    assert(retained && !cleared);
}

} // verus!
