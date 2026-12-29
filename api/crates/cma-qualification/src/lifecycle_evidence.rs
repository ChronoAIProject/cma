//! Validate private qualification observations against independently pinned scope and provenance.
//! This module has no transport or authority to dispatch an operation.

mod receipt;
mod types;

pub use receipt::{
    FaultKind, FaultObservation, FaultStatus, HandoffResult, Observation, ObservationReceipt,
    OwnershipFailure, RenewalResult, SelectedObservation, WitnessKind,
};
pub use types::{
    Artifact, Authority, Digest, Lane, ScalarError, Source, Stamp, TimestampNs, WitnessContext,
    WitnessScope,
};

#[cfg(feature = "controls")]
use crate::scope::QualificationObservation;
use sha2::{Digest as _, Sha256};
use std::cmp::Ordering;
use types::opaque_id;

pub use crate::evidence_rules::MAX_RECEIPT_BYTES;
use crate::evidence_rules::{
    clock_order, receipt_decision, receipt_size_allowed, window_decision, ClockOrder,
    ReceiptChecks, ReceiptDecision, WindowDecision,
};

/// Identity and time bounds obtained from a selected case and its trusted observer.
/// The artifact hash must come from the capture or import authority independently of the receipt.
pub struct WitnessExpectation {
    pub context: WitnessContext,
    pub kind: WitnessKind,
    pub authority: Option<Authority>,
    pub clock_id: String,
    pub artifact: Artifact,
    pub window: ObservationWindow,
    pub fault: Option<FaultIdentity>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ObservationWindow {
    pub opened_at: TimestampNs,
    pub expires_at: TimestampNs,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FaultIdentity {
    pub fault_id: String,
    pub scope_ref: String,
    pub fixture_ref: String,
}

pub enum WitnessInput<'a> {
    Missing,
    #[cfg(feature = "controls")]
    Hook {
        observation: &'a QualificationObservation,
        observed_at: &'a Stamp,
    },
    /// Capture from the private socket with the plan digest pinned independently.
    PrivateObserver {
        observation: &'a SelectedObservation,
        plan_digest: Digest,
        observed_at: &'a Stamp,
    },
    /// Complete sanitized extract from a trusted operator intake. The caller
    /// records the original signed material separately.
    OperatorReceipt(&'a [u8]),
}

#[derive(Debug, Eq, PartialEq)]
pub enum WitnessValidation {
    Complete(Box<QualifiedWitness>),
    Contradictory(WitnessError),
    Unavailable(UnavailableReason),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnavailableReason {
    Missing,
    Expired,
    Incomplete,
    AmbiguousClock,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum WitnessError {
    #[error("qualification expectation is malformed")]
    InvalidExpectation,
    #[error("qualification receipt is malformed")]
    MalformedReceipt,
    #[error("qualification receipt exceeds its size bound")]
    OversizedReceipt,
    #[error("qualification candidate differs")]
    CandidateMismatch,
    #[error("qualification scope differs")]
    ScopeMismatch,
    #[error("qualification source or clock differs")]
    SourceMismatch,
    #[error("qualification authority differs")]
    AuthorityMismatch,
    #[error("qualification observation type differs")]
    KindMismatch,
    #[error("qualification receipt digest differs")]
    ArtifactMismatch,
    #[error("qualification private plan differs")]
    PlanMismatch,
    #[error("qualification event occurs outside the observation window")]
    InvalidTime,
}

/// A complete scoped observation. It can prove an observed failure.
#[derive(Debug, Eq, PartialEq)]
pub struct QualifiedWitness {
    receipt: ObservationReceipt,
    artifact: Artifact,
}

impl QualifiedWitness {
    pub fn receipt(&self) -> &ObservationReceipt {
        &self.receipt
    }

    pub fn artifact(&self) -> &Artifact {
        &self.artifact
    }
}

/// Canonical bytes for the hook adapter. Hash these bytes at capture and keep
/// them as the sanitized artifact associated with the eventual witness.
#[cfg(feature = "controls")]
pub fn normalize_hook_observation(
    context: &WitnessContext,
    observation: &QualificationObservation,
    observed_at: &Stamp,
) -> Result<Vec<u8>, WitnessError> {
    let receipt = ObservationReceipt::from_hook(context, observation, observed_at)?;
    hook_bytes(&receipt)
}

/// Serialize the exact private observation and the authenticated capture metadata.
pub fn normalize_private_observation(
    context: &WitnessContext,
    observation: &SelectedObservation,
    observed_at: &Stamp,
) -> Result<Vec<u8>, WitnessError> {
    let receipt = observation.receipt(context, observed_at)?;
    if !receipt.structurally_valid() {
        return Err(WitnessError::MalformedReceipt);
    }
    serde_json::to_vec(&(observation, receipt)).map_err(|_| WitnessError::MalformedReceipt)
}

#[cfg(feature = "controls")]
fn hook_bytes(receipt: &ObservationReceipt) -> Result<Vec<u8>, WitnessError> {
    if !receipt.structurally_valid() {
        return Err(WitnessError::MalformedReceipt);
    }
    serde_json::to_vec(receipt).map_err(|_| WitnessError::MalformedReceipt)
}

// formal: open — Match the full receipt and time decision across decoding and type-specific outcomes. | validate
pub fn validate_witness(
    expected: &WitnessExpectation,
    input: WitnessInput<'_>,
    now: TimestampNs,
) -> WitnessValidation {
    validate(expected, input, now).unwrap_or_else(WitnessValidation::Contradictory)
}

// formal: open — Compose expectation, receipt, window, renewal and fault checks with their exact error precedence. | evidence_rules::receipt_decision
fn validate(
    expected: &WitnessExpectation,
    input: WitnessInput<'_>,
    now: TimestampNs,
) -> Result<WitnessValidation, WitnessError> {
    if !expected.valid() {
        return Err(WitnessError::InvalidExpectation);
    }
    let (receipt, digest) = match input {
        WitnessInput::Missing => return Ok(unavailable(UnavailableReason::Missing)),
        #[cfg(feature = "controls")]
        WitnessInput::Hook {
            observation,
            observed_at,
        } => {
            let receipt =
                ObservationReceipt::from_hook(&expected.context, observation, observed_at)?;
            let bytes = hook_bytes(&receipt)?;
            (receipt, Digest(Sha256::digest(bytes).into()))
        }
        WitnessInput::PrivateObserver {
            observation,
            plan_digest,
            observed_at,
        } => {
            if observation.plan_digest() != plan_digest {
                return Err(WitnessError::PlanMismatch);
            }
            let receipt = observation.receipt(&expected.context, observed_at)?;
            let bytes = normalize_private_observation(&expected.context, observation, observed_at)?;
            (receipt, Digest(Sha256::digest(bytes).into()))
        }
        WitnessInput::OperatorReceipt(bytes) => {
            if expected.context.source == Source::QualificationHook {
                return Err(WitnessError::SourceMismatch);
            }
            if !receipt_size_allowed(bytes.len()) {
                return Err(WitnessError::OversizedReceipt);
            }
            let receipt =
                serde_json::from_slice(bytes).map_err(|_| WitnessError::MalformedReceipt)?;
            (receipt, Digest(Sha256::digest(bytes).into()))
        }
    };
    match receipt_decision(ReceiptChecks {
        valid: receipt.structurally_valid(),
        candidate: receipt.context.scope.candidate_sha == expected.context.scope.candidate_sha,
        scope: receipt.context.scope == expected.context.scope,
        source_and_clock: receipt.context.source == expected.context.source
            && receipt.context.source_ref == expected.context.source_ref
            && receipt.observed_at.clock_id == expected.clock_id,
        kind: receipt.observation.kind() == expected.kind,
        authority: receipt.authority == expected.authority,
        artifact: digest == expected.artifact.sha256,
    }) {
        ReceiptDecision::Malformed => return Err(WitnessError::MalformedReceipt),
        ReceiptDecision::Candidate => return Err(WitnessError::CandidateMismatch),
        ReceiptDecision::Scope => return Err(WitnessError::ScopeMismatch),
        ReceiptDecision::Source => return Err(WitnessError::SourceMismatch),
        ReceiptDecision::Kind => return Err(WitnessError::KindMismatch),
        ReceiptDecision::Authority => return Err(WitnessError::AuthorityMismatch),
        ReceiptDecision::Artifact => return Err(WitnessError::ArtifactMismatch),
        ReceiptDecision::Accepted => {}
    }
    if now >= expected.window.expires_at {
        return Ok(unavailable(UnavailableReason::Expired));
    }

    let (earliest, latest) = receipt.observed_at.bounds();
    let opened = expected.window.opened_at.as_nanos();
    let now_ns = now.as_nanos();
    match window_decision(earliest, latest, opened, now_ns) {
        WindowDecision::Outside => return Err(WitnessError::InvalidTime),
        WindowDecision::Ambiguous => return Ok(unavailable(UnavailableReason::AmbiguousClock)),
        WindowDecision::Contained => {}
    }

    if let Observation::Renewal {
        result: RenewalResult::Committed { expires_at_ms },
    } = &receipt.observation
    {
        let expires_ns =
            u128::try_from(*expires_at_ms).map_err(|_| WitnessError::InvalidTime)? * 1_000_000;
        if expires_ns <= earliest {
            return Err(WitnessError::InvalidTime);
        }
        if expires_ns <= latest {
            return Ok(unavailable(UnavailableReason::AmbiguousClock));
        }
    }
    if let Observation::OperatorFault { fault } = &receipt.observation {
        let identity = expected
            .fault
            .as_ref()
            .ok_or(WitnessError::InvalidExpectation)?;
        if fault.fault_id != identity.fault_id
            || fault.scope_ref != identity.scope_ref
            || fault.fixture_ref != identity.fixture_ref
        {
            return Err(WitnessError::ScopeMismatch);
        }
        if fault.begin.clock_id != expected.clock_id
            || fault
                .end
                .as_ref()
                .is_some_and(|end| end.clock_id != expected.clock_id)
        {
            return Err(WitnessError::SourceMismatch);
        }
        let Some(end) = fault.end.as_ref().filter(|_| fault.outcome_code.is_some()) else {
            return Ok(unavailable(UnavailableReason::Incomplete));
        };
        let order = [
            order(&fault.begin, &receipt.observed_at),
            order(&receipt.observed_at, end),
        ];
        if order.contains(&Some(Ordering::Greater))
            || fault.begin.bounds().1 < opened
            || end.bounds().0 > now_ns
        {
            return Err(WitnessError::InvalidTime);
        }
        if order.contains(&None) || fault.begin.bounds().0 < opened || end.bounds().1 > now_ns {
            return Ok(unavailable(UnavailableReason::AmbiguousClock));
        }
    }
    if receipt.observation.unavailable() {
        return Ok(unavailable(UnavailableReason::Incomplete));
    }
    Ok(WitnessValidation::Complete(Box::new(QualifiedWitness {
        receipt,
        artifact: expected.artifact.clone(),
    })))
}

impl WitnessExpectation {
    fn valid(&self) -> bool {
        let is_fault = matches!(self.kind, WitnessKind::OperatorFault(_));
        self.context.scope.valid()
            && opaque_id(&self.context.source_ref)
            && opaque_id(&self.clock_id)
            && self.artifact.valid()
            && self.authority.is_none_or(Authority::valid)
            && self.window.opened_at < self.window.expires_at
            && is_fault == self.fault.is_some()
            && is_fault == (self.context.source != Source::QualificationHook)
            && self.fault.as_ref().is_none_or(|identity| {
                [
                    &identity.fault_id,
                    &identity.scope_ref,
                    &identity.fixture_ref,
                ]
                .into_iter()
                .all(|id| opaque_id(id))
            })
    }
}

fn unavailable(reason: UnavailableReason) -> WitnessValidation {
    WitnessValidation::Unavailable(reason)
}

// formal: core — Project same-clock monotonic readings and wall-clock bounds into the clock relation. | evidence_rules::clock_order
fn order(first: &Stamp, second: &Stamp) -> Option<Ordering> {
    let monotonic = if first.clock_id == second.clock_id {
        first
            .mono_ns
            .zip(second.mono_ns)
            .map(|(left, right)| (left.as_nanos(), right.as_nanos()))
    } else {
        None
    };
    match clock_order(first.bounds(), second.bounds(), monotonic) {
        ClockOrder::Before => Some(Ordering::Less),
        ClockOrder::Equal => Some(Ordering::Equal),
        ClockOrder::After => Some(Ordering::Greater),
        ClockOrder::Ambiguous => None,
    }
}

#[cfg(all(test, feature = "controls"))]
mod tests;
