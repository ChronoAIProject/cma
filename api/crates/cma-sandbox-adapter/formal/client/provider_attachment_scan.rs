use cma_sandbox_adapter::hosted_provider_attachment_scan::*;
use vstd::prelude::*;

verus! {

pub fn all_order_observations() {
    let accepted = attachment_orders_allow_issue(&[None, Some(true)]);
    let refused = attachment_orders_allow_issue(&[None, Some(true), Some(false)]);
    assert(accepted && !refused); // checks attachment_orders_rule with provider_attachment_scan::all_order_observations in provider_attachment_scan::late_order_refusal_and_first_exact_receipt
}

pub fn first_matching_receipt() {
    let found = first_attachment_receipt(&[Some(("old", "op")), None, Some(("boot", "op")), Some(("boot", "op"))], "boot", "op");
    let absent = first_attachment_receipt(&[Some(("boot", "other")), None], "boot", "op");
    assert(found == Some(2) && absent is None); // checks first_attachment_receipt_rule with provider_attachment_scan::first_matching_receipt in provider_attachment_scan::late_order_refusal_and_first_exact_receipt
}

pub fn exact_boot_id() {
    let valid = attachment_boot_id_allowed(b"0123456789abcdef0123456789abcdef");
    let uppercase = attachment_boot_id_allowed(b"0123456789abcdef0123456789abcdeF");
    let length = attachment_boot_id_allowed(b"0123456789abcdef");
    assert(valid && !uppercase && !length); // checks attachment_boot_id_rule with provider_attachment_scan::exact_boot_id in provider_attachment_scan::boot_id_checks_all_bytes
}

}
