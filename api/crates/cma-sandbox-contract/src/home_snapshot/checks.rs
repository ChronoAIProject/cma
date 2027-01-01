#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("checks_spec.rs");

// Rule — Require a nonzero capture epoch and verify the original capture and class identifiers.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires snapshot_capture_has_one_answer(epoch, capture, class, valid_capture, valid_class),
    ensures home_snapshot_capture_rule(epoch, capture, class, valid_capture, valid_class, result),
))]
pub fn check_capture<'a, C, S>(
    epoch: u64,
    capture: &'a str,
    class: &'a str,
    valid_capture: C,
    valid_class: S,
) -> bool
where
    C: FnOnce(&'a str) -> bool,
    S: FnOnce(&'a str) -> bool,
{
    epoch != 0
        && capture.as_bytes().len() <= 253
        && valid_capture(capture)
        && class.as_bytes().len() <= 253
        && valid_class(class)
}

// Rule — Check the exact capture and digest before checking the original snapshot reference and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires snapshot_receipt_has_one_answer(capture, expected_capture, same_digest, reference, generation, valid_reference, valid_generation),
    ensures home_snapshot_receipt_rule(
        capture, expected_capture, same_digest, reference, generation,
        valid_reference, valid_generation, result,
    ),
))]
pub fn check_receipt<'a, D, R, G>(
    capture: &str,
    expected_capture: &str,
    same_digest: D,
    reference: &'a str,
    generation: &'a str,
    valid_reference: R,
    valid_generation: G,
) -> bool
where
    D: FnOnce() -> bool,
    R: FnOnce(&'a str) -> bool,
    G: FnOnce(&'a str) -> bool,
{
    capture == expected_capture
        && same_digest()
        && reference.as_bytes().len() <= 253
        && valid_reference(reference)
        && generation.as_bytes().len() <= 253
        && valid_generation(generation)
}
