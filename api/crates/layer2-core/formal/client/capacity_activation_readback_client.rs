use layer2_core::sandbox::agent_capacity_recovery::activation::capacity_activation_readback;
use vstd::prelude::*;

verus! {
fn progress_requires_the_exact_completed_publication_and_verified_control() {
    let exact = capacity_activation_readback(true, false, true, true, 7, 7, true, 4, 4, 9, 9);
    let progress = capacity_activation_readback(false, true, true, true, 7, 7, true, 4, 5, 9, 10);
    let no_control = capacity_activation_readback(false, false, true, true, 7, 7, true, 4, 5, 9, 10);
    let wrong_receipt = capacity_activation_readback(false, true, false, true, 7, 7, true, 4, 5, 9, 10);
    let wrong_target = capacity_activation_readback(false, true, true, false, 7, 7, true, 4, 5, 9, 10);
    let wrong_fence = capacity_activation_readback(false, true, true, true, 7, 8, true, 4, 5, 9, 10);
    let other_agent = capacity_activation_readback(false, true, true, true, 7, 7, false, 4, 5, 9, 10);
    let rewind = capacity_activation_readback(false, true, true, true, 7, 7, true, 4, 5, 9, 8);
    assert(exact && progress && !no_control && !wrong_receipt && !wrong_target && !wrong_fence && !other_agent && !rewind); // checks capacity_activation_readback_rule with progress_requires_the_exact_completed_publication_and_verified_control in sandbox::agent_capacity_recovery::tests::recovery_restart::current::completed_activation_allows_only_verified_output_progress
}
}
