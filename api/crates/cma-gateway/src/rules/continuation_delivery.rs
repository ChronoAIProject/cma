//! Prepare the retained reply and require its exact confirmation.

use crate::response_rules::matches_text;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("continuation_delivery_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ContinuationDelivery<'a> {
    pub target_prefix: &'static str,
    pub target: &'a str,
    pub target_suffix: &'static str,
    pub idempotency_header: &'static str,
    pub idempotency_prefix: &'static str,
    pub notification: &'a str,
    pub text_field: &'static str,
    pub text: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures continuation_delivery_plan_rule(target, notification, text, result)))]
pub fn continuation_delivery_plan<'a>(
    target: &'a str,
    notification: &'a str,
    text: &'a str,
) -> ContinuationDelivery<'a> {
    ContinuationDelivery {
        target_prefix: "/v1/reply-targets/",
        target,
        target_suffix: "/messages",
        idempotency_header: "idempotency-key",
        idempotency_prefix: "actor-login:",
        notification,
        text_field: "text",
        text,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures continuation_receipt_fields_rule(result)))]
pub fn continuation_receipt_fields() -> (&'static str, &'static str) {
    ("delivery", "outcome")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures continuation_confirmed_receipt_rule(outcome, receipt, result)))]
pub fn continuation_confirmed_receipt<T>(outcome: Option<&str>, receipt: T) -> Option<T> {
    if matches_text(outcome, "confirmed") {
        Some(receipt)
    } else {
        None
    }
}
