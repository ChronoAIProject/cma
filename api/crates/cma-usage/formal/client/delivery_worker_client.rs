use cma_usage::{
    allocated_transport_rules::TransportError, completeness_delivery::StatementDelivery,
    delivery_worker_rules::*,
};
use vstd::prelude::*;

verus! {

pub fn export_transport_can_only_use_the_capture_namespace() {
    proof {
        reveal_strlit("cma-staging");
        reveal_strlit("cma-live");
    }
    let same = export_namespace_matches("cma-staging", "cma-staging");
    let different = export_namespace_matches("cma-staging", "cma-live");
    assert(same && !different); // checks export_namespace_matches_rule as export_namespace_matches with delivery_worker_client::export_transport_can_only_use_the_capture_namespace in export_worker_roster::worker_passes_the_exact_namespace_receipt_and_outcomes
}

pub fn a_retained_receipt_reaches_the_audit_branch_with_its_payload() {
    let audit = event_lookup(true, Ok(Some(73u64)));
    let direct = event_lookup(false, Ok(Some(74u64)));
    let missing = event_lookup::<u64>(true, Ok(None));
    assert(matches!(audit, EventLookup::AuditReceipt(73)) // checks event_lookup_rule as event_lookup with delivery_worker_client::a_retained_receipt_reaches_the_audit_branch_with_its_payload in export_worker_roster::worker_passes_the_exact_namespace_receipt_and_outcomes
        && matches!(direct, EventLookup::UseReceipt(74))
        && matches!(missing, EventLookup::CheckCursorAndSubmit));
}

pub fn an_audited_receipt_requires_a_cursor_at_or_past_its_event() {
    let earlier = audit_cursor_covers(16, 17);
    let exact = audit_cursor_covers(17, 17);
    let later = audit_cursor_covers(18, 17);
    assert(!earlier && exact && later); // checks audit_cursor_covers_rule as audit_cursor_covers with delivery_worker_client::an_audited_receipt_requires_a_cursor_at_or_past_its_event in export_worker_roster::worker_passes_the_exact_namespace_receipt_and_outcomes
}

pub fn an_unavailable_statement_waits_while_identity_conflict_holds_the_stream() {
    let predecessor = statement_response::<u64>(&Err(TransportError::Prerequisite));
    let conflict = statement_response::<u64>(&Err(TransportError::Conflict));
    let throttle = statement_response::<u64>(&Err(TransportError::RateLimited(23)));
    let unavailable = statement_response::<u64>(&Err(TransportError::Unavailable));
    assert(matches!(predecessor, (StatementDelivery::Prerequisite, None)) // checks statement_response_rule as statement_response with delivery_worker_client::an_unavailable_statement_waits_while_identity_conflict_holds_the_stream in export_worker_roster::worker_passes_the_exact_namespace_receipt_and_outcomes
        && matches!(conflict, (StatementDelivery::Conflict, None))
        && matches!(throttle, (StatementDelivery::Retry, Some(23)))
        && matches!(unavailable, (StatementDelivery::Retry, None)));
}

pub fn only_producer_forbidden_fences_the_producer_and_stops_sweeping() {
    let accepted = event_delivery(Ok(75u64));
    let forbidden = event_delivery::<u64>(Err(TransportError::Forbidden));
    let retry = event_delivery::<u64>(Err(TransportError::RateLimited(97)));
    let unauthorized = event_delivery::<u64>(Err(TransportError::Unauthorized));
    let conflict = event_delivery::<u64>(Err(TransportError::Conflict));
    assert(matches!(accepted, EventDelivery::Accepted(75)) // checks event_delivery_rule as event_delivery with delivery_worker_client::only_producer_forbidden_fences_the_producer_and_stops_sweeping in export_worker_roster::worker_passes_the_exact_namespace_receipt_and_outcomes
        && matches!(forbidden, EventDelivery::FenceProducerAndStop)
        && (retry matches EventDelivery::Retry { delay: Some(97), reason } && reason@ == "rate_limited"@)
        && (unauthorized matches EventDelivery::Retry { delay: None, reason } && reason@ == "producer_unauthorized"@)
        && (conflict matches EventDelivery::Hold(reason) && reason@ == "identity_conflict"@));
}


pub fn receipt_wakes_only_for_a_newly_persisted_matching_payer() {
    let payer = Some(("nyxid", "account"));
    let accepted = cma_usage::delivery_worker_rules::receipt_wake_payer(false, true, true, "nyxid", payer);
    let not_recorded = cma_usage::delivery_worker_rules::receipt_wake_payer(false, true, false, "nyxid", payer);
    assert(not_recorded.is_none()); // checks receipt_wake_payer_rule as receipt_wake_payer with delivery_worker_client::receipt_wakes_only_for_a_newly_persisted_matching_payer in export_worker_roster::receipt_wake_requires_a_newly_persisted_matching_payer
    let audit = cma_usage::delivery_worker_rules::receipt_wake_payer(true, true, true, "nyxid", payer);
    let refused = cma_usage::delivery_worker_rules::receipt_wake_payer(false, false, true, "nyxid", payer);
    let foreign = cma_usage::delivery_worker_rules::receipt_wake_payer(false, true, true, "other", payer);
    let anonymous = cma_usage::delivery_worker_rules::receipt_wake_payer(false, true, true, "nyxid", None);
    assert(accepted == Some("account") && audit.is_none() && refused.is_none() && foreign.is_none() && anonymous.is_none());
}

}
