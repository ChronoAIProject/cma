use cma_operation::outcome::{classify, Evidence, Outcome};

#[test]
fn partitions_effect_outcomes() {
    for (evidence, expected) in [
        (Evidence::Stale, Outcome::Stale),
        (Evidence::Discard { confirmed: true }, Outcome::Discarded),
        (Evidence::Discard { confirmed: false }, Outcome::Unavailable),
        (Evidence::Receipt { valid: true }, Outcome::Complete),
        (Evidence::Receipt { valid: false }, Outcome::InvalidReceipt),
        (Evidence::Unavailable, Outcome::Unavailable),
    ] {
        assert_eq!(classify(evidence), expected, "{evidence:?}");
    }
}
