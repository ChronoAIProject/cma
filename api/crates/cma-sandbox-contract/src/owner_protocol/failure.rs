//! Closed ownership diagnostics: no peer text, addresses, identities or credentials.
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

impl OwnershipFailure {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
        result.phase == phase, result.reason == reason, result.http_status == None,
        result.protocol == None, result.lease_ms == None))]
    pub const fn new(phase: OwnershipPhase, reason: OwnershipFailureReason) -> Self {
        Self {
            phase,
            reason,
            http_status: None,
            protocol: None,
            lease_ms: None,
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
        result.phase == self.phase, result.reason == self.reason, result.http_status == Some(status),
        result.protocol == self.protocol, result.lease_ms == self.lease_ms))]
    pub fn with_status(mut self, status: u16) -> Self {
        self.http_status = Some(status);
        self
    }

    // Rule — Retain the exact status and phase, separating missing route and authorization refusals.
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

pub(super) struct RevokeOnDrop<'a, T: super::TransportAuthority + ?Sized>(
    pub(super) &'a T,
    pub(super) OwnershipPhase,
);

impl<T: super::TransportAuthority + ?Sized> Drop for RevokeOnDrop<'_, T> {
    fn drop(&mut self) {
        self.0
            .revoke_from(ReceiverRevocationSource::Failure(self.1));
    }
}
