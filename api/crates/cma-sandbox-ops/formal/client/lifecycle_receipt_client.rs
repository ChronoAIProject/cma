use cma_sandbox_ops::lifecycle_receipt_rules::{
    lifecycle_preparation_lookup, lifecycle_receipt_fields, lifecycle_stored_status,
};
use vstd::prelude::*;

verus! {

pub fn check_lifecycle_receipt_fields_rule() {
    let ready = lifecycle_receipt_fields(false, None, Some("agent"), None);
    let conflict = lifecycle_receipt_fields(false, Some("reason"), Some("agent"), None);
    let limit = lifecycle_receipt_fields(true, Some("reason"), Some("agent"), None);
    let overwritten = lifecycle_receipt_fields(true, None, None, Some(503));
    let missing = lifecycle_receipt_fields(false, None, None, Some(503));
    let ghost ready_exact = ready.is_some() && ready.unwrap().0@ == "ready"@ && ready.unwrap().1 == 200u16;
    let ghost conflict_exact = conflict.is_some() && conflict.unwrap().0@ == "failed"@ && conflict.unwrap().1 == 409u16;
    let ghost limit_exact = limit.is_some() && limit.unwrap().0@ == "failed"@ && limit.unwrap().1 == 429u16;
    let ghost override_exact = overwritten.is_some() && overwritten.unwrap().0@ == "failed"@ && overwritten.unwrap().1 == 503u16;
    assert(ready_exact && conflict_exact && limit_exact && override_exact && missing.is_none()); // checks lifecycle_receipt_fields_rule with check_lifecycle_receipt_fields_rule in lifecycle_readiness::lifecycle_receipt_preserves_original_http_edges
}

pub fn check_lifecycle_stored_status_rule() {
    let below = lifecycle_stored_status(99);
    let first = lifecycle_stored_status(100);
    let last = lifecycle_stored_status(999);
    let above = lifecycle_stored_status(1000);
    let ghost exact = below.is_none() && first == Some(100u16)
        && last == Some(999u16) && above.is_none();
    assert(exact); // checks lifecycle_stored_status_rule with check_lifecycle_stored_status_rule in lifecycle_readiness::lifecycle_receipt_preserves_original_http_edges
}

pub fn check_lifecycle_preparation_lookup_rule() {
    let exact = lifecycle_preparation_lookup("failed", Some("generic"), "generic");
    let other = lifecycle_preparation_lookup("failed", Some("other"), "generic");
    let ready = lifecycle_preparation_lookup("ready", Some("generic"), "generic");
    let absent = lifecycle_preparation_lookup("failed", None, "generic");
    assert(exact && !other && !ready && !absent); // checks lifecycle_preparation_lookup_rule with check_lifecycle_preparation_lookup_rule in lifecycle_readiness::lifecycle_receipt_preserves_original_http_edges
}

}
