verus! {

pub open spec fn startup_proof_rule(input: StartupProof, answer: Result<(), StartupProofRefusal>) -> bool {
    match input {
        StartupProof::MissingSlot => answer == Err(StartupProofRefusal::MissingSlot),
        StartupProof::Purge { stored, observed } => {
            let equal = stored is Some && stored.unwrap() as int == observed as int;
            (equal && answer == Ok(())) || (!equal && answer == Err(StartupProofRefusal::Fence))
        },
        StartupProof::Checkout { observed_on_purge, effect_refused } =>
            ((observed_on_purge || effect_refused) && answer == Ok(()))
            || (!observed_on_purge && !effect_refused && answer == Err(StartupProofRefusal::CheckoutCause)),
    }
}

} // verus!
