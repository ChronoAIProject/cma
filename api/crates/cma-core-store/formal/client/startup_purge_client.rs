use cma_core_store::operation_rules::startup_purge::*;
use vstd::prelude::*;

verus! {

pub fn check_startup_proof(input: StartupProof) {
    let result = startup_proof(input);
    reveal(startup_proof_rule);
    let ghost exact = match input {
        StartupProof::MissingSlot => result == Err(StartupProofRefusal::MissingSlot),
        StartupProof::Purge { stored, observed } => {
            let same = stored is Some && stored.unwrap() as int == observed as int;
            if same { result == Ok(()) } else { result == Err(StartupProofRefusal::Fence) }
        },
        StartupProof::Checkout { observed_on_purge, effect_refused } =>
            if !observed_on_purge && !effect_refused { result == Err(StartupProofRefusal::CheckoutCause) }
            else { result == Ok(()) },
    };
    assert(exact); // checks startup_proof_rule with startup_purge_client::check_startup_proof in startup_purge::a_purge_needs_a_representable_matching_fence
}

} // verus!
