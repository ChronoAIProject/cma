use cma_sandbox_domain::interruption::validate_interruption;
use cma_sandbox_domain::SandboxModelError;
use vstd::prelude::*;

verus! {

pub fn check_interruption_validation(time: Option<u64>, memory: u32) {
    let observed = validate_interruption(time, memory);
    assert((observed is Ok) == (time is Some && memory > 0)); // checks interruption_validation_rule with interruption_client::check_interruption_validation in interruption::retained_interruption_requires_valid_time_and_positive_limit
    let bad = validate_interruption(None, 1);
    assert(bad == Err(SandboxModelError::InvalidValue { field: "sandbox.interruption" }));
    let zero = validate_interruption(Some(3), 0);
    assert(zero == Err(SandboxModelError::InvalidValue { field: "sandbox.interruption" }));
    let valid = validate_interruption(Some(3), 1);
    assert(valid is Ok);
}

} // verus!
