use cma_sandbox_contract::receiver_failure::retirement_capture_matches_owner;

#[test]
fn retirement_refusal_requires_the_exact_live_owner() {
    let active = (1, "agent", "holder", 9);
    assert!(retirement_capture_matches_owner(active, active));

    for observed in [
        (2, "agent", "holder", 9),
        (1, "other-agent", "holder", 9),
        (1, "agent", "other-holder", 9),
        (1, "agent", "holder", 8),
    ] {
        assert!(!retirement_capture_matches_owner(active, observed));
    }
}
