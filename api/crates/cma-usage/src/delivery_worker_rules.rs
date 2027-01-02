//! Delivery decisions using the actual result of each custody and transport call.

use crate::{allocated_transport_rules::TransportError, completeness_delivery::StatementDelivery};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("delivery_worker_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum EventLookup<R> {
    UseReceipt(R),
    AuditReceipt(R),
    CheckCursorAndSubmit,
    Refuse(TransportError),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum EventDelivery<R> {
    Accepted(R),
    Hold(&'static str),
    FenceProducerAndStop,
    Retry { delay: Option<u64>, reason: &'static str },
}

#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures
    export_namespace_matches_rule(capture, configured, matched)
))]
pub fn export_namespace_matches(capture: &str, configured: &str) -> bool {
    capture == configured
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures event_lookup_rule(audit, response, plan)))]
pub fn event_lookup<R>(audit: bool, response: Result<Option<R>, TransportError>) -> EventLookup<R> {
    match response {
        Ok(Some(receipt)) if audit => EventLookup::AuditReceipt(receipt),
        Ok(Some(receipt)) => EventLookup::UseReceipt(receipt),
        Ok(None) => EventLookup::CheckCursorAndSubmit,
        Err(error) => EventLookup::Refuse(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures audit_cursor_covers_rule(contiguous, sequence, current)))]
pub fn audit_cursor_covers(contiguous: u64, sequence: u64) -> bool {
    contiguous >= sequence
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures statement_response_rule(response, plan)))]
pub fn statement_response<R>(response: &Result<R, TransportError>) -> (StatementDelivery, Option<u64>) {
    match response {
        Ok(_) => (StatementDelivery::Accepted, None),
        Err(TransportError::Conflict) => (StatementDelivery::Conflict, None),
        Err(TransportError::Invalid) => (StatementDelivery::Invalid, None),
        Err(TransportError::Prerequisite) => (StatementDelivery::Prerequisite, None),
        Err(TransportError::RateLimited(seconds)) => (StatementDelivery::Retry, Some(*seconds)),
        Err(_) => (StatementDelivery::Retry, None),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures event_delivery_rule(response, plan)))]
pub fn event_delivery<R>(response: Result<R, TransportError>) -> EventDelivery<R> {
    match response {
        Ok(receipt) => EventDelivery::Accepted(receipt),
        Err(TransportError::Forbidden) => EventDelivery::FenceProducerAndStop,
        Err(TransportError::Invalid) => EventDelivery::Hold("invalid_contract"),
        Err(TransportError::Conflict) => EventDelivery::Hold("identity_conflict"),
        Err(TransportError::Unauthorized) => EventDelivery::Retry { delay: None, reason: "producer_unauthorized" },
        Err(TransportError::CursorChanged) => EventDelivery::Retry { delay: None, reason: "cursor_changed" },
        Err(TransportError::Prerequisite) => EventDelivery::Retry { delay: None, reason: "prerequisite_missing" },
        Err(TransportError::RateLimited(seconds)) => EventDelivery::Retry { delay: Some(seconds), reason: "rate_limited" },
        Err(TransportError::Unavailable) => EventDelivery::Retry { delay: None, reason: "outcome_unknown" },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    receipt_wake_payer_rule(audit, accepted, recorded, expected_issuer, owner, result)
))]
pub fn receipt_wake_payer<'a>(
    audit: bool,
    accepted: bool,
    recorded: bool,
    expected_issuer: &str,
    owner: Option<(&str, &'a str)>,
) -> Option<&'a str> {
    if audit || !accepted || !recorded {
        return None;
    }
    match owner {
        Some((issuer, payer)) if issuer == expected_issuer => Some(payer),
        _ => None,
    }
}
