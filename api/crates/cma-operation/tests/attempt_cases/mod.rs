use cma_operation::attempt::{
    effect_budget, effect_opening, prepared_effect, EffectBudget, EffectOpening, PreparedEffect,
};

#[test]
fn effect_attempt_keeps_phase_and_budget_decisions() {
    assert_eq!(effect_opening(true), EffectOpening::WaitForCleanup);
    assert_eq!(effect_opening(false), EffectOpening::SampleBudget);
    assert_eq!(effect_budget(None::<u64>), EffectBudget::FenceExpired);
    assert_eq!(effect_budget(Some(71u64)), EffectBudget::Proceed(71u64));
    assert_eq!(effect_budget(Some(0u64)), EffectBudget::Proceed(0u64));
    assert_eq!(prepared_effect(true), PreparedEffect::Settled);
    assert_eq!(prepared_effect(false), PreparedEffect::ResolveTarget);
}
