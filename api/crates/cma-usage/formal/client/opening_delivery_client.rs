use cma_usage::{opening_delivery::*, opening_replay::OpeningClaim};
use vstd::prelude::*;

verus! {

pub fn held_claim_keeps_the_durable_lease(previous: &PreviousDelivery<'_>, wrong: &str)
    requires previous.status is Held, previous.destination@ != wrong@,
        previous.generation == 4, previous.sequence == 1, previous.part == Some(-1i64),
        previous.kind matches Some(kind) && kind@ == "stream_open"@,
        previous.reason matches Some(tag) && tag@ == "opening_replay"@,
        !previous.has_receipt,
{
    let denied = delivery_claim(Some(previous), wrong, false);
    let lease = delivery_claim(Some(previous), previous.destination, false);
    assert(denied is Skip && (lease matches DeliveryClaim::Claim(lease) && lease.status is Held && lease.opening is ReceiptOnly && lease.generation == 5 && lease.pause_seconds == 0)); // checks delivery_claim_rule as delivery_claim with opening_delivery_client::held_claim_keeps_the_durable_lease in opening_delivery_keeps_the_held_fence_and_exact_wire_dispositions
}

pub fn final_receipt_absence_cannot_post() {
    let absent = opening_next_action::<u64>(OpeningClaim::ReceiptOnly, false, Ok(None));
    let unavailable = opening_next_action::<u64>(
        OpeningClaim::ReceiptOnly, false, Err(TransportError::Unavailable));
    let received = opening_next_action(OpeningClaim::ReceiptOnly, false, Ok(Some(9u64)));
    let resend = opening_next_action::<u64>(OpeningClaim::ReplayAfter(30i64), false, Ok(None));
    assert((absent matches ReceiptAction::Refuse(TransportError::MissingFinalReceipt)) && (unavailable matches ReceiptAction::Refuse(TransportError::Unavailable)) && (received matches ReceiptAction::Use(9)) && resend is CheckCursorAndSubmit); // checks opening_next_action_rule as opening_next_action with opening_delivery_client::final_receipt_absence_cannot_post in opening_delivery_keeps_the_held_fence_and_exact_wire_dispositions
}

pub fn only_a_final_receipt_absence_disposes_of_the_read() {
    let unavailable = event_disposition::<u64>(Err(TransportError::Unavailable));
    let absent = event_disposition::<u64>(Err(TransportError::MissingFinalReceipt));
    let malformed = event_disposition::<u64>(Err(TransportError::Invalid));
    let refused = event_disposition::<u64>(Err(TransportError::InvalidRequest));
    assert((unavailable matches EventDisposition::Retry { delay: None, reason } && reason@ == "outcome_unknown"@) && (absent matches EventDisposition::Hold(reason) && reason@ == "outcome_unknown"@) && (malformed matches EventDisposition::Hold(reason) && reason@ == "invalid_response"@) && (refused matches EventDisposition::Hold(reason) && reason@ == "invalid_request"@)); // checks event_disposition_rule as event_disposition with opening_delivery_client::only_a_final_receipt_absence_disposes_of_the_read in opening_delivery_keeps_the_held_fence_and_exact_wire_dispositions
}

pub fn a_temporary_final_read_remains_held_and_eligible() {
    let delayed = delivery_finish::<u64>(OpeningClaim::ReceiptOnly,
        DeliveryOutcome::Retry { seconds: 81, reason: "outcome_unknown" });
    let final_hold = delivery_finish::<u64>(
        OpeningClaim::ReceiptOnly, DeliveryOutcome::Hold("outcome_unknown"));
    let normal = delivery_finish::<u64>(OpeningClaim::Ordinary,
        DeliveryOutcome::Retry { seconds: 0, reason: "outcome_unknown" });
    assert(delayed.claimed_status is Held && delayed.status is Held && delayed.reason == Some("opening_replay") && delayed.seconds == 81 && final_hold.status is Held && final_hold.reason == Some("outcome_unknown") && final_hold.seconds == 0 && normal.claimed_status is Pending && normal.status is Pending && normal.seconds == 1); // checks delivery_finish_rule as delivery_finish with opening_delivery_client::a_temporary_final_read_remains_held_and_eligible in opening_delivery_keeps_the_held_fence_and_exact_wire_dispositions
}

pub fn only_the_exact_event_post_400_is_recoverable() {
    let code = Some("produced_at_in_future");
    let events = ["usage-events"];
    let receipts = ["usage-receipts", "receipt"];
    let deep = ["usage-events", "extra"];
    let accepted = event_rejection(400, true, &events, code);
    let rejected = event_rejection(400, true, &events, Some("invalid_request"));
    let malformed = event_rejection(400, true, &events, None);
    let wrong_path = event_rejection(400, true, &receipts, code);
    let wrong_method = event_rejection(400, false, &events, code);
    let wrong_status = event_rejection(409, true, &events, code);
    let extra_path = event_rejection(400, true, &deep, code);
    proof { reveal_strlit("usage-events"); reveal_strlit("usage-receipts"); }
    assert(accepted == Some(TransportError::ProducedAtInFuture) && rejected == Some(TransportError::InvalidRequest) && malformed == Some(TransportError::Invalid) && wrong_path.is_none() && wrong_method.is_none() && wrong_status.is_none() && extra_path.is_none()); // checks event_rejection_rule as event_rejection with opening_delivery_client::only_the_exact_event_post_400_is_recoverable in opening_delivery_keeps_the_held_fence_and_exact_wire_dispositions
}

}
