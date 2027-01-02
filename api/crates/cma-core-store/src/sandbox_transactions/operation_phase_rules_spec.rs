verus! {

pub open spec fn confirmed_transition_rule(outcome: TransitionOutcome, confirmed: Confirmed<()>) -> bool {
    &&& (confirmed is Applied) == (outcome is Applied)
    &&& (confirmed is StaleFence) == (outcome is StaleFence)
    &&& (confirmed is Superseded) == (outcome is Superseded)
}

pub open spec fn fence_refusal_rule<T>(fence: FenceCheck, refusal: Option<Confirmed<T>>) -> bool {
    &&& (refusal is None) == (fence is Current)
    &&& fence is StaleFence ==> refusal == Some(Confirmed::<T>::StaleFence)
    &&& fence is Superseded ==> refusal == Some(Confirmed::<T>::Superseded)
}

pub open spec fn missing_claim_rule<T>(fence: FenceCheck, refused: Confirmed<T>) -> bool {
    &&& (refused is StaleFence) == (fence is StaleFence)
    &&& (refused is Superseded) == !(fence is StaleFence)
}

} // verus!
