#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_settlement_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiverSettlementFailure {
    Deadline,
    Unavailable,
    IncompatibleProtocol,
    Invalid,
    AuthorityLost,
    Unclassified,
}

impl ReceiverSettlementFailure {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures failure_label(self, result)))]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Deadline => "deadline",
            Self::Unavailable => "unavailable",
            Self::IncompatibleProtocol => "incompatible_protocol",
            Self::Invalid => "invalid",
            Self::AuthorityLost => "authority_lost",
            Self::Unclassified => "unclassified",
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transient_failure(self, result)))]
    pub fn is_transient(self) -> bool {
        match self {
            Self::Deadline | Self::Unavailable => true,
            Self::IncompatibleProtocol
            | Self::Invalid
            | Self::AuthorityLost
            | Self::Unclassified => false,
        }
    }
}

use std::sync::{Arc, OnceLock};

mod classification;
pub use classification::{
    hyper_observation, io_failure, kube_observation, kube_status_failure, reqwest_observation, terminal_evidence,
    IoObservation, KubeObservation,
};

// formal: core — Keep the first classified IO cause in the actual error chain. | Error source and IO kind boundary | Inspect native errors in order and return the first result of the proved classification. | receiver_settlement::classification::io_failure
pub fn transport_failure(error: &(dyn std::error::Error + 'static)) -> ReceiverSettlementFailure {
    use std::io::ErrorKind;
    use ReceiverSettlementFailure as Failure;
    let mut cause = Some(error);
    while let Some(error) = cause {
        if let Some(error) = error.downcast_ref::<std::io::Error>() {
            let observation = match error.kind() {
                ErrorKind::TimedOut => IoObservation::Timeout,
                ErrorKind::ConnectionRefused => IoObservation::Refused,
                ErrorKind::ConnectionReset => IoObservation::Reset,
                ErrorKind::ConnectionAborted => IoObservation::Aborted,
                ErrorKind::NetworkUnreachable => IoObservation::NetworkUnreachable,
                ErrorKind::HostUnreachable => IoObservation::HostUnreachable,
                ErrorKind::BrokenPipe => IoObservation::BrokenPipe,
                ErrorKind::UnexpectedEof => IoObservation::UnexpectedEof,
                _ => IoObservation::Other,
            };
            if let Some(failure) = io_failure(observation) {
                return failure;
            }
        }
        cause = error.source();
    }
    Failure::Unclassified
}

/// A terminal validation result survives cancellation and diagnostic awaits.
/// Transient observations are never retained here or reused by a later attempt.
#[derive(Clone, Default)]
pub struct ReceiverSettlementWatch(Arc<OnceLock<ReceiverSettlementFailure>>);

impl ReceiverSettlementWatch {
    // formal: core — Retain only the first terminal settlement result. | Atomic OnceLock boundary | Apply the proved terminal condition and let the existing lock elect the first recorded observation. | receiver_settlement::classification::terminal_evidence
    pub fn record(&self, failure: ReceiverSettlementFailure) {
        if let Some(failure) = terminal_evidence(failure) {
            let _ = self.0.set(failure);
        }
    }

    // formal: blocked — Copy the optional observation already retained by the shared lock. | Standard library OnceLock read | Read the same lock used by record, which admits observations through receiver_settlement::classification::terminal_evidence. | receiver_settlement::terminal_watch_keeps_the_first_nontransient_failure
    pub fn terminal(&self) -> Option<ReceiverSettlementFailure> {
        self.0.get().copied()
    }
}
