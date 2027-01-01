use cma_sandbox_contract::home_snapshot::checks::{check_capture, check_receipt};
use cma_sandbox_contract::home_snapshot::checks::{snapshot_capture_has_one_answer, home_snapshot_capture_rule};
use cma_sandbox_contract::home_snapshot::checks::{snapshot_receipt_has_one_answer, home_snapshot_receipt_rule};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_snapshot_capture_epoch_and_text(capture: &str, class: &str)
    requires capture.spec_bytes().len() <= 253, class.spec_bytes().len() <= 253,
{
    let missing_epoch = check_capture(
        0, capture, class,
        |_: &str| -> (valid: bool) ensures valid { true },
        |_: &str| -> (valid: bool) ensures valid { true },
    );
    assert(!missing_epoch); // checks home_snapshot_capture_rule with check_snapshot_capture_epoch_and_text in home_snapshot::snapshot_capture_and_receipt_keep_epoch_and_original_identity
    let original = check_capture(
        8, capture, class,
        |_: &str| -> (valid: bool) ensures valid { true },
        |_: &str| -> (valid: bool) ensures valid { true },
    );
    assert(original);
}

pub fn check_snapshot_receipt_identity(reference: &str, generation: &str)
    requires reference.spec_bytes().len() <= 253, generation.spec_bytes().len() <= 253,
{
    let unrelated = check_receipt(
        "recorded", "different", || -> (same: bool) ensures same { true },
        reference, generation,
        |_: &str| -> (valid: bool) ensures valid { true },
        |_: &str| -> (valid: bool) ensures valid { true },
    );
    proof {
        reveal_strlit("recorded");
        reveal_strlit("different");
    }
    assert(!unrelated); // checks home_snapshot_receipt_rule with check_snapshot_receipt_identity in home_snapshot::snapshot_capture_and_receipt_keep_epoch_and_original_identity
    let original = check_receipt(
        "recorded", "recorded", || -> (same: bool) ensures same { true },
        reference, generation,
        |_: &str| -> (valid: bool) ensures valid { true },
        |_: &str| -> (valid: bool) ensures valid { true },
    );
    assert(original);
}

#[verifier::prophetic]
proof fn check_capture_has_one_answer<'a, C: FnOnce(&'a str) -> bool, S: FnOnce(&'a str) -> bool>(
    epoch: u64, capture: &'a str, class: &'a str, valid_capture: C, valid_class: S, one: bool, other: bool,
)
    requires
        snapshot_capture_has_one_answer(epoch, capture, class, valid_capture, valid_class),
        home_snapshot_capture_rule(epoch, capture, class, valid_capture, valid_class, one),
        home_snapshot_capture_rule(epoch, capture, class, valid_capture, valid_class, other),
    ensures
        one == other,
{
}

#[verifier::prophetic]
proof fn home_snapshot_receipt_has_one_answer<
    'a, D: FnOnce() -> bool, R: FnOnce(&'a str) -> bool, G: FnOnce(&'a str) -> bool,
>(
    capture: &str, expected_capture: &str, same_digest: D, reference: &'a str, generation: &'a str, valid_reference: R, valid_generation: G, one: bool, other: bool,
)
    requires
        snapshot_receipt_has_one_answer(capture, expected_capture, same_digest, reference, generation, valid_reference, valid_generation),
        home_snapshot_receipt_rule(
        capture, expected_capture, same_digest, reference, generation,
        valid_reference, valid_generation, one,
    ),
        home_snapshot_receipt_rule(
        capture, expected_capture, same_digest, reference, generation,
        valid_reference, valid_generation, other,
    ),
    ensures
        one == other,
{
}

}
