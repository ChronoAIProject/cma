use cma_usage::{self as usage, usage_export::EvidenceError, DeliveryDecision, DeliveryStatus};
use vstd::prelude::*;

verus! {

fn check_retained_delivery(generation: i64, length: usize) {
    let valid = usage::retained_delivery_valid(1, generation, DeliveryStatus::Accepted, true, true, length);
    assert(valid <==> generation > 0 && length == 64); // checks retained_delivery_rule as export_retained_delivery with check_retained_delivery in allocated_delivery::allocated_delivery_preserves_v1_cursor_and_claim_coordinates
    let absent = usage::retained_delivery_valid(1, 1, DeliveryStatus::Accepted, false, true, 64);
    let pending = usage::retained_delivery_valid(1, 1, DeliveryStatus::Pending, false, true, 64);
    assert(!absent && pending);
}

fn check_claim_predecessor(sequence: u64) {
    let prior = usage::claim_predecessor(sequence);
    assert(prior.is_none() <==> sequence <= 1);
    assert(prior matches Some(value) ==> value as int + 1 == sequence as int); // checks claim_predecessor_rule as export_claim_predecessor with check_claim_predecessor in allocated_delivery::allocated_delivery_preserves_v1_cursor_and_claim_coordinates
    let first = usage::claim_predecessor(1);
    let next = usage::claim_predecessor(2);
    assert(first.is_none() && next == Some(1));
}

fn check_claim_status(audit: bool) {
    let pending = usage::claim_status(audit, Some(DeliveryStatus::Pending));
    let accepted = usage::claim_status(audit, Some(DeliveryStatus::Accepted));
    assert(pending == !audit && accepted == audit); // checks claim_status_rule as export_claim_status with check_claim_status in allocated_delivery::allocated_delivery_preserves_v1_cursor_and_claim_coordinates
    let held = usage::claim_status(true, Some(DeliveryStatus::Held));
    let initial = usage::claim_status(false, None);
    assert(!held && initial);
}

fn check_claim_generation(previous: i64) {
    let next = usage::claim_generation(Some(previous));
    assert(next matches Ok(value) ==> value as int == previous as int + 1); // checks claim_generation_rule as export_claim_generation with check_claim_generation in allocated_delivery::allocated_delivery_preserves_v1_cursor_and_claim_coordinates
    let first = usage::claim_generation(None);
    let full = usage::claim_generation(Some(i64::MAX));
    assert(first == Ok(1) && full == Err(EvidenceError::Corrupt));
}

fn check_delivery_update(seconds: u64, reason: &'static str) {
    let retry = usage::delivery_update(DeliveryDecision::Retry { seconds, reason });
    assert(retry is Ok && retry->Ok_0.status is Pending && !retry->Ok_0.write_receipt);
    assert(retry->Ok_0.reason == Some(reason) && 1 <= retry->Ok_0.delay_seconds <= 3600);
    let accepted = usage::delivery_update(DeliveryDecision::Accepted { validated: true, same_receipt: None });
    assert(accepted is Ok && accepted->Ok_0.delay_seconds == 600 && accepted->Ok_0.write_receipt); // checks delivery_update_rule as export_delivery_update with check_delivery_update in allocated_delivery::allocated_delivery_completion_binds_receipt_and_exact_delays
    let changed = usage::delivery_update(DeliveryDecision::Accepted { validated: true, same_receipt: Some(false) });
    assert(changed is Err && changed->Err_0 == EvidenceError::Corrupt);
    let forbidden = usage::delivery_update(DeliveryDecision::ProducerForbidden);
    assert(forbidden is Ok && forbidden->Ok_0.status is ProducerForbidden && forbidden->Ok_0.delay_seconds == 0);
}

}
