use vstd::string::StringSliceAdditionalSpecFns;

verus! {

#[verifier::prophetic]
pub open spec fn home_snapshot_capture_rule<'a, C: FnOnce(&'a str) -> bool, S: FnOnce(&'a str) -> bool>(
    epoch: u64,
    capture: &'a str,
    class: &'a str,
    valid_capture: C,
    valid_class: S,
    result: bool,
) -> bool {
    if epoch == 0 || capture.spec_bytes().len() > 253 {
        !result
    } else if result {
        valid_capture.ensures((capture,), true)
            && class.spec_bytes().len() <= 253 && valid_class.ensures((class,), true)
    } else {
        valid_capture.ensures((capture,), false)
            || (valid_capture.ensures((capture,), true)
                && (class.spec_bytes().len() > 253 || valid_class.ensures((class,), false)))
    }
}

#[verifier::prophetic]
pub open spec fn home_snapshot_receipt_rule<
    'a, D: FnOnce() -> bool, R: FnOnce(&'a str) -> bool, G: FnOnce(&'a str) -> bool,
>(
    capture: &str,
    expected_capture: &str,
    same_digest: D,
    reference: &'a str,
    generation: &'a str,
    valid_reference: R,
    valid_generation: G,
    result: bool,
) -> bool {
    if capture@ != expected_capture@ {
        !result
    } else if result {
        same_digest.ensures((), true)
            && reference.spec_bytes().len() <= 253 && valid_reference.ensures((reference,), true)
            && generation.spec_bytes().len() <= 253 && valid_generation.ensures((generation,), true)
    } else {
        same_digest.ensures((), false)
            || (same_digest.ensures((), true)
                && (reference.spec_bytes().len() > 253 || valid_reference.ensures((reference,), false)))
            || (same_digest.ensures((), true)
                && reference.spec_bytes().len() <= 253 && valid_reference.ensures((reference,), true)
                && (generation.spec_bytes().len() > 253 || valid_generation.ensures((generation,), false)))
    }
}

#[verifier::prophetic]
pub open spec fn snapshot_text_has_one_answer<'a, F: FnOnce(&'a str) -> bool>(
    text: &'a str, validate: F,
) -> bool {
    &&& validate.requires((text,))
    &&& (validate.ensures((text,), true) || validate.ensures((text,), false))
    &&& !(validate.ensures((text,), true) && validate.ensures((text,), false))
}

#[verifier::prophetic]
pub open spec fn snapshot_capture_has_one_answer<'a, C: FnOnce(&'a str) -> bool, S: FnOnce(&'a str) -> bool>(
    epoch: u64, capture: &'a str, class: &'a str, valid_capture: C, valid_class: S,
) -> bool {
    epoch != 0 && capture.spec_bytes().len() <= 253 ==> {
        &&& snapshot_text_has_one_answer(capture, valid_capture)
        &&& (valid_capture.ensures((capture,), true) && class.spec_bytes().len() <= 253
            ==> snapshot_text_has_one_answer(class, valid_class))
    }
}

#[verifier::prophetic]
pub open spec fn snapshot_receipt_has_one_answer<
    'a, D: FnOnce() -> bool, R: FnOnce(&'a str) -> bool, G: FnOnce(&'a str) -> bool,
>(
    capture: &str, expected_capture: &str, same_digest: D, reference: &'a str, generation: &'a str,
    valid_reference: R, valid_generation: G,
) -> bool {
    capture@ == expected_capture@ ==> {
        &&& crate::home_routing::home_bool_has_one_answer(same_digest)
        &&& (same_digest.ensures((), true) && reference.spec_bytes().len() <= 253 ==> {
            &&& snapshot_text_has_one_answer(reference, valid_reference)
            &&& (valid_reference.ensures((reference,), true) && generation.spec_bytes().len() <= 253
                ==> snapshot_text_has_one_answer(generation, valid_generation))
        })
    }
}

}
