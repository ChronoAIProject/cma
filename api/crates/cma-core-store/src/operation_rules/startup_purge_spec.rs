verus! {

pub open spec fn startup_proof_rule(proof: StartupProof, answer: Result<(), StartupProofRefusal>) -> bool {
    match proof {
        StartupProof::MissingSlot => answer == Err(StartupProofRefusal::MissingSlot),
        StartupProof::Purge { stored, observed } => {
            let equal = stored matches Some(fence) && fence as int == observed as int;
            (equal && answer is Ok) || (!equal && answer == Err(StartupProofRefusal::Fence))
        },
        StartupProof::Checkout { observed_on_purge, effect_refused } =>
            ((observed_on_purge || effect_refused) && answer is Ok)
            || (!observed_on_purge && !effect_refused && answer == Err(StartupProofRefusal::CheckoutCause)),
    }
}

} // verus!
