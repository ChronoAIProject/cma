//! Decide under which fixed names the custody of a receiver is recorded.

use super::Settlement;
use cma_sandbox_contract::owner_protocol::{
    OwnershipFailure, OwnershipFailureReason, OwnershipPhase, ReceiverCleanup,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("diagnostic_rules_spec.rs");

/// One observation of the negotiation with a receiver.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NegotiationEvent {
    First(OwnershipFailure),
    Operation {
        stage: &'static str,
        reason: OwnershipFailureReason,
    },
    Recorded,
    Unconfirmed(OwnershipFailureReason),
}

/// The level, the message and the fields of one record. An absent field is not written.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventRecord {
    pub warns: bool,
    pub message: &'static str,
    pub phase: Option<OwnershipPhase>,
    pub stage: Option<&'static str>,
    pub reason: Option<OwnershipFailureReason>,
    pub http_status: Option<u16>,
    pub protocol: Option<u32>,
    pub lease_ms: Option<u64>,
}

/// Rule — The lease of a challenge is recorded as applied or rejected.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures applied_outcome_result(applied, outcome)))]
pub fn applied_outcome(applied: bool) -> &'static str {
    if applied {
        "applied"
    } else {
        "rejected"
    }
}

/// Rule — The first failure is written only by a store whose diagnostics are on.
#[cfg_attr(verus_keep_ghost, verus_spec(recorded => ensures recorded_failure_result(diagnostics, recorded)))]
pub fn failure_is_recorded(diagnostics: Option<bool>) -> bool {
    match diagnostics {
        Some(enabled) => enabled,
        None => false,
    }
}

/// Rule — A write that succeeds is recorded. Every other end stays unconfirmed under its own reason.
#[cfg_attr(verus_keep_ghost, verus_spec(event => ensures recording_end_result(written, event)))]
pub fn recording_end(written: Result<(), OwnershipFailureReason>) -> NegotiationEvent {
    match written {
        Ok(()) => NegotiationEvent::Recorded,
        Err(reason) => NegotiationEvent::Unconfirmed(reason),
    }
}

/// Rule — A finished cleanup is recorded under the kind of its settlement.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures settlement_outcome_result(settlement, outcome)))]
pub fn settlement_outcome(settlement: Settlement) -> &'static str {
    match settlement {
        Settlement::Released => "released",
        Settlement::Superseded { .. } => "superseded",
    }
}

/// Rule — Every proof of a stopped receiver has its own name and message. Without a receiver nothing is recorded.
#[cfg_attr(verus_keep_ghost, verus_spec(record => ensures cleanup_record_result(cleanup, record)))]
pub fn cleanup_record(cleanup: ReceiverCleanup) -> Option<(&'static str, &'static str)> {
    match cleanup {
        ReceiverCleanup::Acknowledged => Some(("acknowledged", "Receiver revocation acknowledged")),
        ReceiverCleanup::StoppedAfterPause => Some((
            "stopped_after_pause",
            "Receiver stopped after committed Pause",
        )),
        ReceiverCleanup::StoppedBeforeRevive => Some((
            "stopped_before_revive",
            "Receiver from the boot replaced by committed Revive is absent",
        )),
        ReceiverCleanup::StoppedBeforeImageUpdate => Some((
            "stopped_before_image_update",
            "Receiver from the boot replaced by committed Image Update is absent",
        )),
        ReceiverCleanup::StoppedAfterRetirement => Some((
            "stopped_after_retirement",
            "Receiver stopped after committed Retirement",
        )),
        ReceiverCleanup::NoReceiver => None,
    }
}

/// Rule — Only a failure that is stored is recorded as information. Every other event warns, with its own message and exactly its own fields.
#[cfg_attr(verus_keep_ghost, verus_spec(record => ensures event_record_result(event, record)))]
pub fn event_record(event: NegotiationEvent) -> EventRecord {
    match event {
        NegotiationEvent::First(failure) => EventRecord {
            warns: true,
            message: "Receiver ownership negotiation failed",
            phase: Some(failure.phase),
            stage: None,
            reason: Some(failure.reason),
            http_status: failure.http_status,
            protocol: failure.protocol,
            lease_ms: failure.lease_ms,
        },
        NegotiationEvent::Operation { stage, reason } => EventRecord {
            warns: true,
            message: "Receiver ownership operation failed",
            phase: None,
            stage: Some(stage),
            reason: Some(reason),
            http_status: None,
            protocol: None,
            lease_ms: None,
        },
        NegotiationEvent::Recorded => EventRecord {
            warns: false,
            message: "Receiver ownership failure durably recorded",
            phase: None,
            stage: None,
            reason: None,
            http_status: None,
            protocol: None,
            lease_ms: None,
        },
        NegotiationEvent::Unconfirmed(reason) => EventRecord {
            warns: true,
            message: "Receiver ownership failure persistence unconfirmed",
            phase: None,
            stage: None,
            reason: Some(reason),
            http_status: None,
            protocol: None,
            lease_ms: None,
        },
    }
}
