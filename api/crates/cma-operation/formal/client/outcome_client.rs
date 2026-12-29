use cma_operation::outcome::{classify, Evidence, Outcome};

verus! {

pub fn check_effect_outcomes() {
    let unconfirmed = classify(Evidence::Discard { confirmed: false });
    assert(unconfirmed is Unavailable); // checks outcome_result with check_effect_outcomes in outcome_cases::partitions_effect_outcomes
    let discard = classify(Evidence::Discard { confirmed: true });
    assert(discard is Discarded);
    let invalid = classify(Evidence::Receipt { valid: false });
    assert(invalid is InvalidReceipt);
    let complete = classify(Evidence::Receipt { valid: true });
    assert(complete is Complete);
    let stale = classify(Evidence::Stale);
    assert(stale is Stale);
}

}
