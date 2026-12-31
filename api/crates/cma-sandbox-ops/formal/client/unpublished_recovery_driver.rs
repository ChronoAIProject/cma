use cma_sandbox_ops::worker::lifecycle::unpublished_recovery_rules::*;

verus! {
pub fn check_unsettled_recovery_rule() {
    let empty = unsettled_recovery::<u8>(None);
    assert(empty);
    let present = unsettled_recovery(Some(&0u8));
    assert(!present); // checks unsettled_recovery_rule with check_unsettled_recovery_rule in unpublished_recovery_driver::unsettled_recovery_rule
}

pub fn check_recovery_receipt_route_rule(id: &str) {
    let present = recovery_receipt_route(Some(id));
    assert(present matches RecoveryReceiptRoute::BootBound(original) && original == id); // checks recovery_receipt_route_rule with check_recovery_receipt_route_rule in unpublished_recovery_driver::recovery_receipt_route_rule
    let empty = recovery_receipt_route(None);
    assert(empty is Nonexecuting);
}

pub fn check_recovery_diagnostic_chars_rule(detail: &str) {
    let result = recovery_diagnostic_chars(detail);
    assert(result@.len() <= 300);
    let empty = recovery_diagnostic_chars("");
    reveal_with_fuel(recovery_visible_chars, 2);
    proof { reveal_strlit(""); }
    assert(""@ =~= Seq::<char>::empty());
    assert(empty@.len() == 0); // checks recovery_diagnostic_chars_rule with check_recovery_diagnostic_chars_rule in unpublished_recovery::quiescence_diagnostic_chars_keep_visible_prefix
}
}
