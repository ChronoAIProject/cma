//! Claim, receipt and durable disposition for a frozen usage event.

use crate::opening_replay::{opening_claim, OpeningClaim};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("opening_delivery_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportError {
    Unavailable,
    RateLimited(u64),
    Unauthorized,
    Forbidden,
    CursorChanged,
    Prerequisite,
    Conflict,
    ProducedAtInFuture,
    InvalidRequest,
    MissingFinalReceipt,
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum DeliveryStatus {
    Pending,
    Accepted,
    Held,
    ProducerForbidden,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreviousDelivery<'a> {
    pub destination: &'a str,
    pub status: DeliveryStatus,
    pub generation: i64,
    pub reason: Option<&'a str>,
    pub has_receipt: bool,
    pub sequence: u64,
    pub part: Option<i64>,
    pub kind: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DeliveryLease {
    pub generation: i64,
    pub status: DeliveryStatus,
    pub reason: Option<&'static str>,
    pub pause_seconds: i64,
    pub opening: OpeningClaim,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeliveryClaim {
    Skip,
    Corrupt,
    Claim(DeliveryLease),
}

// Rule — Bind the destination, previous delivery and frozen opening to the next fenced lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivery_claim_rule(previous, destination, audit, result)))]
pub fn delivery_claim(
    previous: Option<&PreviousDelivery<'_>>,
    destination: &str,
    audit: bool,
) -> DeliveryClaim {
    let Some(previous) = previous else {
        return DeliveryClaim::Claim(DeliveryLease {
            generation: 1,
            status: DeliveryStatus::Pending,
            reason: None,
            pause_seconds: 0,
            opening: OpeningClaim::Ordinary,
        });
    };
    if previous.destination != destination {
        return DeliveryClaim::Skip;
    }
    let recovery_reason = Some("opening_replay");
    let (opening, status, reason, pause_seconds) = match (audit, previous.status) {
        (true, DeliveryStatus::Accepted) | (false, DeliveryStatus::Pending) =>
            (OpeningClaim::Ordinary, DeliveryStatus::Pending, None, 0),
        (false, DeliveryStatus::Held) => {
            let opening = opening_claim(
                previous.sequence, previous.part, previous.kind, true,
                previous.reason, previous.generation, previous.has_receipt,
            );
            let pause = match opening {
                OpeningClaim::ReplayAfter(seconds) => seconds,
                OpeningClaim::ReceiptOnly => 0,
                OpeningClaim::Hold | OpeningClaim::Ordinary => return DeliveryClaim::Skip,
            };
            (opening, DeliveryStatus::Held, recovery_reason, pause)
        }
        _ => return DeliveryClaim::Skip,
    };
    let Some(generation) = previous.generation.checked_add(1) else {
        return DeliveryClaim::Corrupt;
    };
    DeliveryClaim::Claim(DeliveryLease { generation, status, reason, pause_seconds, opening })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReceiptAction<R> {
    Use(R),
    Audit(R),
    CheckCursorAndSubmit,
    Refuse(TransportError),
}

// Rule — A missing receipt authorizes a cursor check and submission only while a send is allowed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures opening_next_action_rule(opening, audit, lookup, result)))]
pub fn opening_next_action<R>(
    opening: OpeningClaim,
    audit: bool,
    lookup: Result<Option<R>, TransportError>,
) -> ReceiptAction<R> {
    match lookup {
        Ok(Some(receipt)) if audit => ReceiptAction::Audit(receipt),
        Ok(Some(receipt)) => ReceiptAction::Use(receipt),
        Ok(None) if matches!(opening, OpeningClaim::ReceiptOnly | OpeningClaim::Hold) =>
            ReceiptAction::Refuse(TransportError::MissingFinalReceipt),
        Ok(None) => ReceiptAction::CheckCursorAndSubmit,
        Err(error) => ReceiptAction::Refuse(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum EventDisposition<R> {
    Accepted(R),
    Retry { delay: Option<u64>, reason: &'static str },
    Hold(&'static str),
    ProducerForbidden,
}

// Rule — Preserve transport failures and distinguish final absence from a temporary error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures event_disposition_rule(response, result)))]
pub fn event_disposition<R>(response: Result<R, TransportError>) -> EventDisposition<R> {
    let unauthorized = "producer_unauthorized";
    match response {
        Ok(receipt) => EventDisposition::Accepted(receipt),
        Err(TransportError::Forbidden) => EventDisposition::ProducerForbidden,
        Err(TransportError::ProducedAtInFuture) => EventDisposition::Hold("produced_at_in_future"),
        Err(TransportError::InvalidRequest) => EventDisposition::Hold("invalid_request"),
        Err(TransportError::MissingFinalReceipt) => EventDisposition::Hold("outcome_unknown"),
        Err(TransportError::Invalid) => EventDisposition::Hold("invalid_response"),
        Err(TransportError::Conflict) => EventDisposition::Hold("identity_conflict"),
        Err(TransportError::Unauthorized) => EventDisposition::Retry { delay: None, reason: unauthorized },
        Err(TransportError::CursorChanged) => EventDisposition::Retry { delay: None, reason: "cursor_changed" },
        Err(TransportError::Prerequisite) => EventDisposition::Retry { delay: None, reason: "prerequisite_missing" },
        Err(TransportError::RateLimited(seconds)) => EventDisposition::Retry { delay: Some(seconds), reason: "rate_limited" },
        Err(TransportError::Unavailable) => EventDisposition::Retry { delay: None, reason: "outcome_unknown" },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeliveryOutcome<R> {
    Accepted(R),
    Retry { seconds: u64, reason: &'static str },
    Hold(&'static str),
    ProducerForbidden,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DeliveryFinish<R> {
    pub claimed_status: DeliveryStatus,
    pub status: DeliveryStatus,
    pub reason: Option<&'static str>,
    pub receipt: Option<R>,
    pub seconds: u64,
}

// Rule — Keep recovery held across a transient failure and retain the original lease fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivery_finish_rule(opening, outcome, &result)))]
pub fn delivery_finish<R>(opening: OpeningClaim, outcome: DeliveryOutcome<R>) -> DeliveryFinish<R> {
    let recovering = matches!(opening, OpeningClaim::ReplayAfter(_) | OpeningClaim::ReceiptOnly);
    let claimed_status = if recovering { DeliveryStatus::Held } else { DeliveryStatus::Pending };
    let recovery_reason = Some("opening_replay");
    let (status, reason, receipt, seconds) = match outcome {
        DeliveryOutcome::Accepted(receipt) => (DeliveryStatus::Accepted, None, Some(receipt), 600),
        DeliveryOutcome::Retry { seconds, .. } if recovering => {
            (DeliveryStatus::Held, recovery_reason, None, seconds.clamp(1, 3600))
        }
        DeliveryOutcome::Retry { seconds, reason } =>
            (DeliveryStatus::Pending, Some(reason), None, seconds.clamp(1, 3600)),
        DeliveryOutcome::Hold(reason) => (DeliveryStatus::Held, Some(reason), None, 0),
        DeliveryOutcome::ProducerForbidden =>
            (DeliveryStatus::ProducerForbidden, Some("producer_forbidden"), None, 0),
    };
    DeliveryFinish { claimed_status, status, reason, receipt, seconds }
}

// Rule — Only the named error on the exact raw event POST admits future-clock recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures event_rejection_rule(status, post, path@, code, result)))]
pub fn event_rejection(
    status: u16,
    post: bool,
    path: &[&str],
    code: Option<&str>,
) -> Option<TransportError> {
    if status != 400 || !post || path.len() != 1 || path[0] != "usage-events" {
        return None;
    }
    let code = code.unwrap_or("");
    if code == "produced_at_in_future" {
        Some(TransportError::ProducedAtInFuture)
    } else if code == "invalid_request" {
        Some(TransportError::InvalidRequest)
    } else {
        Some(TransportError::Invalid)
    }
}
