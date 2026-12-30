use cma_operation::attempt::{
    effect_budget, effect_opening, prepared_effect, EffectBudget,
};

verus! {

pub fn check_effect_opening() {
    let fenced = effect_opening(true);
    assert(fenced is WaitForCleanup); // checks effect_opening_result with check_effect_opening in attempt_cases::effect_attempt_keeps_phase_and_budget_decisions
    let open = effect_opening(false);
    assert(open is SampleBudget);
}

pub fn check_effect_budget() {
    let expired = effect_budget(None::<u64>);
    assert(expired is FenceExpired);
    let open = effect_budget(Some(71u64));
    assert(open == EffectBudget::Proceed(71u64)); // checks effect_budget_result with check_effect_budget in attempt_cases::effect_attempt_keeps_phase_and_budget_decisions
}

pub fn check_prepared_effect() {
    let settled = prepared_effect(true);
    assert(settled is Settled); // checks prepared_effect_result with check_prepared_effect in attempt_cases::effect_attempt_keeps_phase_and_budget_decisions
    let missing = prepared_effect(false);
    assert(missing is ResolveTarget);
}

}
