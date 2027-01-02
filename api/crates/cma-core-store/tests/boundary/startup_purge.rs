use cma_core_store::operation_rules::startup_purge::*;

#[test]
fn a_purge_needs_a_representable_matching_fence() {
    use StartupProof::*;
    use StartupProofRefusal as Refusal;

    assert_eq!(startup_proof(MissingSlot), Err(Refusal::MissingSlot));
    let max = i64::MAX as u64;
    for (stored, observed, expected) in [
        (Some(7), 7, Ok(())),
        (Some(8), 7, Err(Refusal::Fence)),
        (None, 7, Err(Refusal::Fence)),
        (Some(-1), u64::MAX, Err(Refusal::Fence)),
        (Some(i64::MAX), max, Ok(())),
        (None, max + 1, Err(Refusal::Fence)),
        (None, u64::MAX, Err(Refusal::Fence)),
    ] {
        assert_eq!(startup_proof(Purge { stored, observed }), expected);
    }
    for (observed_on_purge, effect_refused, expected) in [
        (false, false, Err(Refusal::CheckoutCause)),
        (false, true, Ok(())),
        (true, false, Ok(())),
        (true, true, Ok(())),
    ] {
        assert_eq!(startup_proof(Checkout { observed_on_purge, effect_refused }), expected);
    }
}
