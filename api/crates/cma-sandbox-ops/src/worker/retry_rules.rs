//! Pure qualification of initial native Create retries.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retry_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct InitialNativeHome {
    pub provisioning_execution: bool,
    pub runtime: bool,
    pub suspended: bool,
    pub retirement: bool,
    pub interruption: bool,
    pub home_recovery: bool,
    pub unpublished_recovery: bool,
    pub runtime_update: bool,
    pub runtime_high_water: u64,
    pub credential_generation: u64,
    pub credential_delivered: bool,
    pub credential_pending: bool,
    pub credential_current: bool,
    pub retained_native_claim: bool,
    pub native_vct: bool,
}

// Rule — A cold Create may qualify its reserved Home only before any runtime, recovery, update or credential custody is admitted, under the original provisioning execution.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_native_home_rule(facts, result)))]
pub fn initial_native_home(facts: InitialNativeHome) -> bool {
    facts.provisioning_execution
        && !facts.runtime
        && !facts.suspended
        && !facts.retirement
        && !facts.interruption
        && !facts.home_recovery
        && !facts.unpublished_recovery
        && !facts.runtime_update
        && facts.runtime_high_water <= 1
        && facts.credential_generation == 0
        && !facts.credential_delivered
        && !facts.credential_pending
        && !facts.credential_current
        && facts.retained_native_claim
        && facts.native_vct
}

// Rule — Only configured cold Create retries under five attempts are labeled by the admitted machine flag.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_native_class_rule(enabled, attempt, eligible, machine, result)))]
pub fn initial_native_class(
    enabled: bool,
    attempt: u32,
    eligible: bool,
    machine: bool,
) -> Option<&'static str> {
    if enabled && attempt < 5 && eligible {
        Some(if machine { "machine" } else { "plain" })
    } else {
        None
    }
}

// Rule — An enabled recheck can inspect only a cold Create whose assigned claim has no Home receipt yet.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_home_recheck_rule(enabled, retry, receipt_absent, claim_assigned, result)))]
pub fn initial_home_recheck(
    enabled: bool,
    retry: bool,
    receipt_absent: bool,
    claim_assigned: bool,
) -> bool {
    enabled && retry && receipt_absent && claim_assigned
}
