//! Closed ownership diagnostics: no peer text, addresses, identities or credentials.
use crate::receiver_settlement::ReceiverSettlementFailure;
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("failure_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum OwnershipPhase {
    Challenge,
    Confirm,
    Renew,
    Revoke,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl OwnershipPhase {
    // Rule — Preserve the closed diagnostic spelling of each ownership observation.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ownership_phase_label(self, result)))]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Challenge => "challenge",
            Self::Confirm => "confirm",
            Self::Renew => "renew",
            Self::Revoke => "revoke",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum OwnershipFailureReason {
    MissingRoute,
    ProtocolMismatch,
    LeaseMismatch,
    HttpAuthRefused,
    HttpRefused,
    MalformedReply,
    LocalCapacityRefused,
    TransportUnavailable,
    Deadline,
    AuthorityLost,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl OwnershipFailureReason {
    // Rule — Preserve the closed diagnostic spelling of each ownership observation.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ownership_reason_label(self, result)))]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MissingRoute => "missing_route",
            Self::ProtocolMismatch => "protocol_mismatch",
            Self::LeaseMismatch => "lease_mismatch",
            Self::HttpAuthRefused => "http_auth_refused",
            Self::HttpRefused => "http_refused",
            Self::MalformedReply => "malformed_reply",
            Self::LocalCapacityRefused => "local_capacity_refused",
            Self::TransportUnavailable => "transport_unavailable",
            Self::Deadline => "deadline",
            Self::AuthorityLost => "authority_lost",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct OwnershipFailure {
    pub phase: OwnershipPhase,
    pub reason: OwnershipFailureReason,
    pub http_status: Option<u16>,
    /// Untrusted numeric observations, never evidence that a reply was accepted.
    pub protocol: Option<u32>,
    pub lease_ms: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl OwnershipFailure {
    // Rule — Keep the supplied phase and reason with no status or receiver observations.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ownership_failure_record(phase, reason, result)))]
    pub const fn new(phase: OwnershipPhase, reason: OwnershipFailureReason) -> Self {
        Self {
            phase,
            reason,
            http_status: None,
            protocol: None,
            lease_ms: None,
        }
    }

    // Rule — Replace only the status, preserving the original failure and both receiver observations.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ownership_status_record(self, status, result)))]
    pub fn with_status(self, status: u16) -> Self {
        Self {
            http_status: Some(status),
            ..self
        }
    }

    // Rule — Retain the exact status and phase, separating missing route and authorization refusals.
    // RFC 9110 §§15.5.2, 15.5.4 and 15.5.5 define 401, 403 and 404.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ownership_http(phase, status, result)))]
    pub fn http(phase: OwnershipPhase, status: u16) -> Self {
        use OwnershipFailureReason::*;
        Self::new(
            phase,
            match status {
                404 => MissingRoute,
                401 | 403 => HttpAuthRefused,
                _ => HttpRefused,
            },
        )
        .with_status(status)
    }
}

/// Local diagnostic context only. Neither value travels on the wire.
#[derive(Clone, Copy)]
pub enum ReceiverRevocationSource {
    ConfirmationDropped,
    Failure(OwnershipPhase),
}

// Rule — Retain an explicit origin before classifying the original exchange refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ownership_settlement_class_rule(observation, origin, result)))]
pub fn ownership_settlement_class(
    observation: OwnershipFailure,
    origin: Option<ReceiverSettlementFailure>,
) -> ReceiverSettlementFailure {
    use ReceiverSettlementFailure as Failure;
    if let Some(origin) = origin {
        return origin;
    }
    match observation.reason {
        OwnershipFailureReason::Deadline => Failure::Deadline,
        OwnershipFailureReason::ProtocolMismatch | OwnershipFailureReason::LeaseMismatch => {
            Failure::IncompatibleProtocol
        }
        OwnershipFailureReason::AuthorityLost => Failure::AuthorityLost,
        OwnershipFailureReason::MalformedReply
        | OwnershipFailureReason::HttpAuthRefused
        | OwnershipFailureReason::HttpRefused
        | OwnershipFailureReason::MissingRoute => Failure::Invalid,
        OwnershipFailureReason::LocalCapacityRefused => Failure::Unavailable,
        OwnershipFailureReason::TransportUnavailable => Failure::Unclassified,
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for OwnershipPhase { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for OwnershipPhase { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for OwnershipFailureReason { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for OwnershipFailureReason { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for OwnershipFailure { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for OwnershipFailure { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
