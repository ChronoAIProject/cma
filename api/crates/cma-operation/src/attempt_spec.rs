verus! {

pub open spec fn effect_opening_result(fencing_rollback: bool, result: EffectOpening) -> bool {
    result is WaitForCleanup <==> fencing_rollback
}

pub open spec fn effect_budget_result<B>(observed: Option<B>, result: EffectBudget<B>) -> bool {
    &&& (result is FenceExpired <==> observed is None)
    &&& (result matches EffectBudget::Proceed(budget) ==> observed == Some(budget))
}

pub open spec fn prepared_effect_result(transferred: bool, result: PreparedEffect) -> bool {
    result is Settled <==> transferred
}

}
