use super::EvidenceError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("delivery_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeliveryStatus {
    Pending,
    Accepted,
    Held,
    ProducerForbidden,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    retained_delivery_rule(version, generation, status, receipt_present, attempt_v4, destination_bytes, result)
))]
pub fn retained_delivery_valid(
    version: u8,
    generation: i64,
    status: DeliveryStatus,
    receipt_present: bool,
    attempt_v4: bool,
    destination_bytes: usize,
) -> bool {
    version == 1
        && generation > 0
        && (!matches!(status, DeliveryStatus::Accepted) || receipt_present)
        && attempt_v4
        && destination_bytes == 64
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_predecessor_rule(sequence, result)))]
pub fn claim_predecessor(sequence: u64) -> Option<u64> {
    if sequence > 1 {
        Some(sequence - 1)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_status_rule(audit, previous, result)))]
pub fn claim_status(audit: bool, previous: Option<DeliveryStatus>) -> bool {
    match (audit, previous) {
        (_, None)
        | (true, Some(DeliveryStatus::Accepted))
        | (false, Some(DeliveryStatus::Pending)) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_generation_rule(previous, result)))]
pub fn claim_generation(previous: Option<i64>) -> Result<i64, EvidenceError> {
    let old = previous.unwrap_or(0);
    if old < -1 || old == i64::MAX {
        Err(EvidenceError::Corrupt)
    } else {
        Ok(old + 1)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeliveryDecision {
    Accepted {
        validated: bool,
        same_receipt: Option<bool>,
    },
    Retry {
        seconds: u64,
        reason: &'static str,
    },
    Held(&'static str),
    ProducerForbidden,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DeliveryUpdate {
    pub status: DeliveryStatus,
    pub reason: Option<&'static str>,
    pub write_receipt: bool,
    pub delay_seconds: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivery_update_rule(decision, result)))]
pub fn delivery_update(decision: DeliveryDecision) -> Result<DeliveryUpdate, EvidenceError> {
    match decision {
        DeliveryDecision::Accepted {
            validated: true,
            same_receipt,
        } if same_receipt != Some(false) => Ok(DeliveryUpdate {
            status: DeliveryStatus::Accepted,
            reason: None,
            write_receipt: true,
            delay_seconds: 600,
        }),
        DeliveryDecision::Accepted { .. } => Err(EvidenceError::Corrupt),
        DeliveryDecision::Retry { seconds, reason } => Ok(DeliveryUpdate {
            status: DeliveryStatus::Pending,
            reason: Some(reason),
            write_receipt: false,
            delay_seconds: seconds.clamp(1, 3600),
        }),
        DeliveryDecision::Held(reason) => Ok(DeliveryUpdate {
            status: DeliveryStatus::Held,
            reason: Some(reason),
            write_receipt: false,
            delay_seconds: 0,
        }),
        DeliveryDecision::ProducerForbidden => Ok(DeliveryUpdate {
            status: DeliveryStatus::ProducerForbidden,
            reason: Some("producer_forbidden"),
            write_receipt: false,
            delay_seconds: 0,
        }),
    }
}
