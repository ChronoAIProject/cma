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

use crate::time_rules::{self, ClockReading, Timing};
use layer2_core::qualification::QualificationObservation;
use sha2::{Digest as _, Sha256};
use types::opaque_id;

pub use crate::evidence_rules::MAX_RECEIPT_BYTES;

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

fn hook_bytes(receipt: &ObservationReceipt) -> Result<Vec<u8>, WitnessError> {
    if !receipt.structurally_valid() {
        return Err(WitnessError::MalformedReceipt);
    }
    serde_json::to_vec(receipt).map_err(|_| WitnessError::MalformedReceipt)
}

pub fn validate_witness(
    expected: &WitnessExpectation,
    input: WitnessInput<'_>,
    now: TimestampNs,
) -> WitnessValidation {
    validate(expected, input, now).unwrap_or_else(WitnessValidation::Contradictory)
}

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
            if !crate::evidence_rules::receipt_size(bytes.len()) {
                return Err(WitnessError::OversizedReceipt);
            }
            let receipt =
                serde_json::from_slice(bytes).map_err(|_| WitnessError::MalformedReceipt)?;
            (receipt, Digest(Sha256::digest(bytes).into()))
        }
    };
    if !receipt.structurally_valid() {
        return Err(WitnessError::MalformedReceipt);
    }
    if receipt.context.scope.candidate_sha != expected.context.scope.candidate_sha {
        return Err(WitnessError::CandidateMismatch);
    }
    if receipt.context.scope != expected.context.scope {
        return Err(WitnessError::ScopeMismatch);
    }
    if receipt.context.source != expected.context.source
        || receipt.context.source_ref != expected.context.source_ref
        || receipt.observed_at.clock_id != expected.clock_id
    {
        return Err(WitnessError::SourceMismatch);
    }
    if receipt.observation.kind() != expected.kind {
        return Err(WitnessError::KindMismatch);
    }
    if receipt.authority != expected.authority {
        return Err(WitnessError::AuthorityMismatch);
    }
    if digest != expected.artifact.sha256 {
        return Err(WitnessError::ArtifactMismatch);
    }
    let opened = expected.window.opened_at.as_nanos();
    let now_ns = now.as_nanos();
    let observation = reading(&receipt.observed_at);
    let deadline_ms = match &receipt.observation {
        Observation::Renewal {
            result: RenewalResult::Committed { expires_at_ms },
        } => Some(*expires_at_ms),
        _ => None,
    };
    match time_rules::within_window(
        opened,
        expected.window.expires_at.as_nanos(),
        now_ns,
        observation,
        deadline_ms,
    ) {
        Timing::Valid => {}
        Timing::Expired => return Ok(unavailable(UnavailableReason::Expired)),
        Timing::Invalid => return Err(WitnessError::InvalidTime),
        Timing::Ambiguous => return Ok(unavailable(UnavailableReason::AmbiguousClock)),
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
        match time_rules::fault_window(
            opened,
            now_ns,
            reading(&fault.begin),
            observation,
            reading(end),
        ) {
            time_rules::FaultTiming::Invalid => return Err(WitnessError::InvalidTime),
            time_rules::FaultTiming::Ambiguous => {
                return Ok(unavailable(UnavailableReason::AmbiguousClock))
            }
            time_rules::FaultTiming::Valid => {}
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
            && time_rules::valid_window(
                self.window.opened_at.as_nanos(),
                self.window.expires_at.as_nanos(),
            )
            && crate::evidence_rules::valid_source(
                is_fault,
                self.fault.is_some(),
                self.context.source,
            )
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

fn reading(stamp: &Stamp) -> ClockReading<'_> {
    let (earliest, latest) = stamp.bounds();
    ClockReading {
        clock: &stamp.clock_id,
        earliest,
        latest,
        monotonic: stamp.mono_ns.map(TimestampNs::as_nanos),
    }
}

#[cfg(test)]
mod tests;
