use cma_sandbox_contract::ingress_budget::diagnostic_text::{add_text_bytes, diagnostic_or_empty, text_chunk_fits};
use vstd::prelude::*;

verus! {

pub fn check_diagnostic_count() {
    let accepted = add_text_bytes(usize::MAX - 3, 3);
    assert(accepted == Some(usize::MAX)); // checks diagnostic_count_rule with ingress_diagnostic_text_client::check_diagnostic_count in ingress_diagnostic_text::diagnostic_count_and_capacity_keep_the_exact_boundary
    let overflow = add_text_bytes(usize::MAX - 3, 4);
    assert(overflow is None);
}

pub fn check_diagnostic_fit() {
    let exact = text_chunk_fits(5, 8, 3);
    assert(exact); // checks diagnostic_fit_rule with ingress_diagnostic_text_client::check_diagnostic_fit in ingress_diagnostic_text::diagnostic_count_and_capacity_keep_the_exact_boundary
    let excess = text_chunk_fits(5, 8, 4);
    assert(!excess);
    let invalid_current = text_chunk_fits(9, 8, 0);
    assert(!invalid_current);
}


pub fn check_diagnostic_or_empty() {
    let original = "fixture diagnostic".to_owned();
    let accepted = diagnostic_or_empty(Ok::<String, u8>(original));
    assert(accepted@ == "fixture diagnostic"@); // checks diagnostic_or_empty_rule with ingress_diagnostic_text_client::check_diagnostic_or_empty in boundary::errors::scoped_adapter_error_preserves_the_existing_failure_on_format_refusal
    let refused = diagnostic_or_empty(Err(1u8));
    assert(refused@.len() == 0);
}

}
