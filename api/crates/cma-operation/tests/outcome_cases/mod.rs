use cma_operation::outcome::{
    classify, construction_input, initialization_publication, Evidence, Outcome, Publication,
};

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

#[test]
fn initialization_construction_input_preserves_the_accepted_response() {
    let selected = construction_input::<u32, &str>;
    assert_eq!(selected(Outcome::Complete, Ok(19)), Ok(Some(19)));
    assert_eq!(selected(Outcome::InvalidReceipt, Ok(19)), Ok(None));
    assert_eq!(selected(Outcome::Discarded, Err("discard")), Err("discard"));
}

#[test]
fn initialization_publication_requires_a_constructed_workspace() {
    let cases = [
        (Outcome::Stale, Err(7), Publication::Conflict),
        (Outcome::Discarded, Err(7), Publication::Discard(7)),
        (
            Outcome::Unavailable,
            Err(7),
            Publication::RetryUnavailable(7),
        ),
        (Outcome::Complete, Ok(Some(9)), Publication::Ready(9)),
        (
            Outcome::Complete,
            Ok(None),
            Publication::RetryInvalidReceipt,
        ),
        (
            Outcome::InvalidReceipt,
            Ok(None),
            Publication::RetryInvalidReceipt,
        ),
        (
            Outcome::InvalidReceipt,
            Ok(Some(9)),
            Publication::RetryInvalidReceipt,
        ),
    ];
    for (outcome, constructed, expected) in cases {
        assert_eq!(initialization_publication(outcome, constructed), expected);
    }
}
