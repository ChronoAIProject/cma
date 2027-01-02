use crate::rules::answers_one_result_to;

verus! {

pub open spec fn native_runtime_id_at(ids: &[String], index: int) -> Seq<char> {
    ids@[index]@
}

pub open spec fn native_runtime_covered(ids: &[String], runtime_id: Seq<char>) -> bool {
    exists |i: int| 0 <= i < ids@.len() && #[trigger] native_runtime_id_at(ids, i) == runtime_id
}

pub open spec fn retirement_cleanup_generation_matches(
    generation: u64, owner: &str, operation: Option<&str>, observed: u64,
) -> bool {
    retirement_provision_covered_rule(Some((generation, owner)), operation, observed, true)
}

pub open spec fn provision_has_retained_cleanup(
    generation: u64, owner: &str, operation: Option<&str>, observed: &[u64],
) -> bool {
    exists |i: int| 0 <= i < observed@.len()
        && retirement_cleanup_generation_matches(generation, owner, operation, #[trigger] observed@[i])
}

#[verifier::prophetic]
pub open spec fn retirement_runtime_is_covered<'a, R: Fn(&'a RuntimeBinding) -> bool>(
    runtime: Option<&'a RuntimeBinding>, ids: &[String], legacy: R,
) -> bool {
    match runtime {
        Some(binding) => native_runtime_covered(ids, binding.runtime_id@)
            || legacy.ensures((binding,), true),
        None => runtime is None,
    }
}

#[verifier::prophetic]
pub open spec fn retirement_provision_is_covered<'a, P, L: FnOnce(&'a P) -> bool>(
    evidence: &RetirementRuntimeEvidence<'a, P>, legacy: L,
) -> bool {
    match evidence.provision {
        Some((reservation, generation, owner)) =>
            provision_has_retained_cleanup(generation, owner, evidence.operation, evidence.reservation_generations)
                || legacy.ensures((reservation,), true),
        None => evidence.provision is None,
    }
}

#[verifier::prophetic]
pub open spec fn retirement_runtime_coverage_answers<'a, P, R, L>(
    evidence: &RetirementRuntimeEvidence<'a, P>, legacy_runtime: R, legacy_provision: L,
) -> bool
where
    R: Fn(&'a RuntimeBinding) -> bool,
    L: FnOnce(&'a P) -> bool,
{
    let current = retirement_runtime_is_covered(evidence.current, evidence.native_runtime_ids, legacy_runtime);
    let suspended = retirement_runtime_is_covered(evidence.suspended, evidence.native_runtime_ids, legacy_runtime);
    &&& match evidence.current {
        Some(binding) => !native_runtime_covered(evidence.native_runtime_ids, binding.runtime_id@)
            ==> answers_one_result_to(legacy_runtime, binding),
        None => evidence.current is None,
    }
    &&& match evidence.suspended {
        Some(binding) => current
            && !native_runtime_covered(evidence.native_runtime_ids, binding.runtime_id@)
            ==> answers_one_result_to(legacy_runtime, binding),
        None => evidence.suspended is None,
    }
    &&& match evidence.provision {
        Some((reservation, generation, owner)) => current && suspended
            && !provision_has_retained_cleanup(generation, owner, evidence.operation, evidence.reservation_generations)
            ==> answers_one_result_to(legacy_provision, reservation),
        None => evidence.provision is None,
    }
}

#[verifier::prophetic]
pub open spec fn retirement_runtime_coverage_result<'a, P, R, L>(
    evidence: &RetirementRuntimeEvidence<'a, P>,
    legacy_runtime: R,
    legacy_provision: L,
    result: Result<(), UncoveredRetirementRuntime>,
) -> bool
where
    R: Fn(&'a RuntimeBinding) -> bool,
    L: FnOnce(&'a P) -> bool,
{
    let current = retirement_runtime_is_covered(evidence.current, evidence.native_runtime_ids, legacy_runtime);
    let suspended = retirement_runtime_is_covered(evidence.suspended, evidence.native_runtime_ids, legacy_runtime);
    let provision = retirement_provision_is_covered(evidence, legacy_provision);
    match result {
        Err(UncoveredRetirementRuntime::Current) => !current,
        Err(UncoveredRetirementRuntime::Suspended) => current && !suspended,
        Err(UncoveredRetirementRuntime::Provision) => current && suspended && !provision,
        Ok(()) => current && suspended && provision,
    }
}

}
