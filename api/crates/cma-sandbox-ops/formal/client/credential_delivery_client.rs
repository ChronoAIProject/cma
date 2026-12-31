use cma_sandbox_ops::credential_delivery_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_credential_delivery_page_full_rule(rows: usize, limit: u16) {
    let advance = credential_delivery_page_full(rows, limit);
    assert(advance ==> rows > 0);
    let full = credential_delivery_page_full(50, 50);
    assert(full);
    let zero = credential_delivery_page_full(0, 0);
    assert(!zero);
    let short = credential_delivery_page_full(49, 50);
    assert(!short);
    let oversized = credential_delivery_page_full(51, 50);
    assert(!oversized); // checks credential_delivery_page_full_rule with credential_delivery_client::check_credential_delivery_page_full_rule in credential_delivery::credential_delivery_page_full_rule
}

pub fn check_credential_delivery_count_rule(delivered: bool) {
    let count = credential_delivery_count(delivered);
    assert(count <= 1);
    let success = credential_delivery_count(true);
    assert(success == 1);
    let skipped = credential_delivery_count(false);
    assert(skipped == 0); // checks credential_delivery_count_rule with credential_delivery_client::check_credential_delivery_count_rule in credential_delivery::credential_delivery_count_rule
}

pub fn check_remember_credential_delivery_error_rule(error: CredentialDeliveryError, saw_error: bool) {
    let selected = remember_credential_delivery_error(error, saw_error);
    assert(saw_error ==> !selected);
    let first = remember_credential_delivery_error(CredentialDeliveryError::Other, false);
    assert(first);
    let later = remember_credential_delivery_error(CredentialDeliveryError::Other, true);
    assert(!later);
    let conflict = remember_credential_delivery_error(CredentialDeliveryError::Conflict, false);
    assert(!conflict); // checks remember_credential_delivery_error_rule with credential_delivery_client::check_remember_credential_delivery_error_rule in credential_delivery::remember_credential_delivery_error_rule
}
}
