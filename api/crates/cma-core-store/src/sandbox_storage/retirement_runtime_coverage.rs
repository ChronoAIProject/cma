//! Validate the runtime and provisioning obligations left by the original Homes.

use cma_sandbox_domain::runtime_binding::RuntimeBinding;

use super::retirement_home_history::retirement_provision_covered;
use crate::rules::{contains_sequence, namespace_in_census};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_runtime_coverage_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementRuntimeEvidence<'a, P> {
    pub current: Option<&'a RuntimeBinding>,
    pub suspended: Option<&'a RuntimeBinding>,
    pub native_runtime_ids: &'a [&'a str],
    pub provision: Option<(&'a P, u64, &'a str)>,
    pub operation: Option<&'a str>,
    pub reservation_generations: &'a [u64],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UncoveredRetirementRuntime {
    Current,
    Suspended,
    Provision,
}

// Rule — Check current runtime, suspended runtime and provisioning in order.
// Each consults legacy history only when its original Home evidence cannot cover it.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires retirement_runtime_coverage_answers(&evidence, legacy_runtime, legacy_provision),
    ensures retirement_runtime_coverage_result(&evidence, legacy_runtime, legacy_provision, result),
))]
pub fn validate_retirement_runtime_coverage<'a, P, R, L>(
    evidence: RetirementRuntimeEvidence<'a, P>,
    legacy_runtime: R,
    legacy_provision: L,
) -> Result<(), UncoveredRetirementRuntime>
where
    R: Fn(&'a RuntimeBinding) -> bool,
    L: FnOnce(&'a P) -> bool,
{
    if let Some(runtime) = evidence.current {
        if !namespace_in_census(evidence.native_runtime_ids, runtime.runtime_id.as_str())
            && !legacy_runtime(runtime)
        {
            return Err(UncoveredRetirementRuntime::Current);
        }
    }
    if let Some(runtime) = evidence.suspended {
        if !namespace_in_census(evidence.native_runtime_ids, runtime.runtime_id.as_str())
            && !legacy_runtime(runtime)
        {
            return Err(UncoveredRetirementRuntime::Suspended);
        }
    }
    if let Some((reservation, generation, owner)) = evidence.provision {
        // Membership supplies the actual observed generation for the retained-custody check.
        let retained = contains_sequence(evidence.reservation_generations, generation)
            && retirement_provision_covered(Some((generation, owner)), evidence.operation, generation);
        if !retained && !legacy_provision(reservation) {
            return Err(UncoveredRetirementRuntime::Provision);
        }
    }
    Ok(())
}
