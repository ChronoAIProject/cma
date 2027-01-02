use cma_sandbox_adapter::hosted_mutation_authority::{
    mutation_origin, mutation_receipt_matches, retained_home_matches, retained_target,
    MutationOrigin, RetainedTarget,
};
use vstd::prelude::*;

verus! {

pub fn check_mutation_origin() {
    let missing = mutation_origin::<u8>(None, 5);
    let zero = mutation_origin(Some((0u64, 21u8)), 5);
    let boundary = mutation_origin(Some((5u64, 22u8)), 5);
    let after = mutation_origin(Some((6u64, 23u8)), 5);
    assert(missing is Missing && zero is Invalid && boundary == MutationOrigin::Receiver(22u8) && after is Invalid); // checks mutation_origin_rule with hosted_mutation_authority_client::check_mutation_origin in hosted_mutation_authority::original_fence_and_retained_target_keep_exact_evidence
}

pub fn check_retained_target() {
    proof { reveal_strlit("sandbox"); reveal_strlit("another"); }
    let absent = retained_target::<u8>(("sandbox", 2), ("sandbox", 2), None);
    let exact = retained_target(("sandbox", 2), ("sandbox", 2), Some(7u8));
    let foreign = retained_target(("sandbox", 2), ("another", 2), Some(7u8));
    let wrong_generation = retained_target(("sandbox", 2), ("sandbox", 3), Some(7u8));
    assert(absent is NoHome && exact == RetainedTarget::VerifyHome(7u8) && foreign is Changed && wrong_generation is Changed); // checks retained_target_rule with hosted_mutation_authority_client::check_retained_target in hosted_mutation_authority::original_fence_and_retained_target_keep_exact_evidence
}

pub fn check_retained_home() {
    proof { reveal_strlit("home"); reveal_strlit("gone"); }
    let same = retained_home_matches("home", "home");
    let other = retained_home_matches("home", "gone");
    assert(same && !other); // checks retained_home_rule with hosted_mutation_authority_client::check_retained_home in hosted_mutation_authority::home_and_echoed_receipt_keep_exact_identity
}

pub fn check_mutation_receipt() {
    proof { reveal_strlit("first"); reveal_strlit("other"); }
    let exact = mutation_receipt_matches((7, "first"), (7, "first"));
    let wrong_fence = mutation_receipt_matches((7, "first"), (8, "first"));
    let wrong_operation = mutation_receipt_matches((7, "first"), (7, "other"));
    assert(exact && !wrong_fence && !wrong_operation); // checks mutation_receipt_rule with hosted_mutation_authority_client::check_mutation_receipt in hosted_mutation_authority::home_and_echoed_receipt_keep_exact_identity
}

}
