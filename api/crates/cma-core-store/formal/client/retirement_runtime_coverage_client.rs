use cma_core_store::sandbox_storage::retirement_runtime_coverage::{
    retirement_provision_is_covered, retirement_runtime_coverage_answers,
    retirement_runtime_coverage_result, retirement_runtime_is_covered,
    validate_retirement_runtime_coverage, RetirementRuntimeEvidence, UncoveredRetirementRuntime,
};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use vstd::prelude::*;

verus! {

fn check_retirement_runtime_coverage<'a, P, R, L>(
    evidence: RetirementRuntimeEvidence<'a, P>, legacy_runtime: R, legacy_provision: L,
)
    where R: Fn(&'a RuntimeBinding) -> bool, L: FnOnce(&'a P) -> bool
    requires retirement_runtime_coverage_answers(&evidence, legacy_runtime, legacy_provision),
{
    let ghost current = retirement_runtime_is_covered(evidence.current, evidence.native_runtime_ids, legacy_runtime);
    let ghost suspended = retirement_runtime_is_covered(evidence.suspended, evidence.native_runtime_ids, legacy_runtime);
    let ghost provision = retirement_provision_is_covered(&evidence, legacy_provision);
    let result = validate_retirement_runtime_coverage(evidence, legacy_runtime, legacy_provision);
    let ghost exact = match (current, suspended, provision) {
        (false, _, _) => result == Err(UncoveredRetirementRuntime::Current),
        (true, false, _) => result == Err(UncoveredRetirementRuntime::Suspended),
        (true, true, false) => result == Err(UncoveredRetirementRuntime::Provision),
        (true, true, true) => result is Ok,
    };
    assert(exact); // checks retirement_runtime_coverage_result as retirement_runtime_coverage with retirement_runtime_coverage_client::check_retirement_runtime_coverage in retirement_runtime_coverage::checks_runtime_and_provision_in_original_order
}

proof fn retirement_runtime_coverage_has_one_answer<'a, P, R, L>(
    evidence: &RetirementRuntimeEvidence<'a, P>, legacy_runtime: R, legacy_provision: L,
    one: Result<(), UncoveredRetirementRuntime>, other: Result<(), UncoveredRetirementRuntime>,
)
    where R: Fn(&'a RuntimeBinding) -> bool, L: FnOnce(&'a P) -> bool
    requires
        retirement_runtime_coverage_answers(evidence, legacy_runtime, legacy_provision),
        retirement_runtime_coverage_result(evidence, legacy_runtime, legacy_provision, one),
        retirement_runtime_coverage_result(evidence, legacy_runtime, legacy_provision, other),
    ensures one == other,
{
    if let (Ok(one), Ok(other)) = (one, other) {
        assert(one == other);
    }
}

}
