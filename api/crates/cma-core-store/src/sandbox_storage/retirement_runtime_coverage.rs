//! Validate the runtime and provisioning obligations left by the original Homes.

use cma_sandbox_domain::runtime_binding::RuntimeBinding;

use super::retirement_home_history::retirement_provision_covered;

#[cfg(verus_keep_ghost)]
use super::retirement_home_history::retirement_provision_covered_rule;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_runtime_coverage_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementRuntimeEvidence<'a, P> {
    pub current: Option<&'a RuntimeBinding>,
    pub suspended: Option<&'a RuntimeBinding>,
    pub native_runtime_ids: &'a [String],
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

#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    ensures found == native_runtime_covered(ids, runtime_id@),
))]
fn has_native_runtime(ids: &[String], runtime_id: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= ids.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] native_runtime_id_at(ids, i) != runtime_id@,
        decreases ids.len() - index,
    ))]
    while index < ids.len() {
        if ids[index].as_str() == runtime_id {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(native_runtime_id_at(ids, index as int) == runtime_id@);
            }
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    ensures found == provision_has_retained_cleanup(generation, owner, operation, observed),
))]
fn has_retained_cleanup(
    generation: u64,
    owner: &str,
    operation: Option<&str>,
    observed: &[u64],
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observed.len(),
            forall |i: int| 0 <= i < index ==> !retirement_cleanup_generation_matches(
                generation, owner, operation, #[trigger] observed@[i],
            ),
        decreases observed.len() - index,
    ))]
    while index < observed.len() {
        if retirement_provision_covered(Some((generation, owner)), operation, observed[index]) {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(retirement_cleanup_generation_matches(generation, owner, operation, observed@[index as int]));
            }
            return true;
        }
        index += 1;
    }
    false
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
        if !has_native_runtime(evidence.native_runtime_ids, runtime.runtime_id.as_str())
            && !legacy_runtime(runtime)
        {
            return Err(UncoveredRetirementRuntime::Current);
        }
    }
    if let Some(runtime) = evidence.suspended {
        if !has_native_runtime(evidence.native_runtime_ids, runtime.runtime_id.as_str())
            && !legacy_runtime(runtime)
        {
            return Err(UncoveredRetirementRuntime::Suspended);
        }
    }
    if let Some((reservation, generation, owner)) = evidence.provision {
        if !has_retained_cleanup(generation, owner, evidence.operation, evidence.reservation_generations)
            && !legacy_provision(reservation)
        {
            return Err(UncoveredRetirementRuntime::Provision);
        }
    }
    Ok(())
}
