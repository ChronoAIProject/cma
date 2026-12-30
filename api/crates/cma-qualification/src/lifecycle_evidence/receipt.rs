//! Sanitized extracts of supported observations and operator receipts.

use super::types::opaque_id;
use super::{Authority, Digest, Source, Stamp, WitnessContext, WitnessError};
use crate::evidence_rules::safe_positive;
#[cfg(feature = "controls")]
use crate::scope::{
    OwnerObservation, OwnershipRefusal, QualificationObservation, QualificationOutcome,
};
#[cfg(feature = "controls")]
use layer2_core::{
    agent_ownership::Settlement,
    qualification::{ControlOperation, ScheduleEffect},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WitnessKind {
    StopSchedule,
    DeleteSchedule,
    Renewal,
    Handoff,
    OperatorFault(FaultKind),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FaultKind {
    AmAbruptLoss,
    RollingRestart,
    RuntimeResponseUncertain,
    RuntimeAuthorityConformance,
    IssuerDelayed,
    SchedulingPending,
    RuntimeBadTarget,
    RuntimeStartExit,
    FixtureSetupFailure,
    ControlledAgentActivity,
    RuntimeUnavailable,
    StreamReconnectDrain,
    CredentialIssuanceFailure,
    AgentStartFailure,
    SavedSessionInvalid,
    LifecycleContention,
    OutboxCompensationReplay,
    OutboxAlertObservation,
    ProviderFinalityObservation,
    OtherApproved,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FaultStatus {
    Observed,
    NotReached,
    Unavailable,
    CleanupFailed,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FaultObservation {
    pub fault_id: String,
    pub kind: FaultKind,
    pub scope_ref: String,
    pub fixture_ref: String,
    pub status: FaultStatus,
    pub outcome_code: Option<String>,
    pub begin: Stamp,
    pub end: Option<Stamp>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnershipFailure {
    Stale,
    IncompatibleProtocol,
    Invalid,
    Unavailable,
}

#[cfg(feature = "controls")]
impl From<OwnershipRefusal> for OwnershipFailure {
    fn from(value: OwnershipRefusal) -> Self {
        match value {
            OwnershipRefusal::Stale => Self::Stale,
            OwnershipRefusal::IncompatibleProtocol => Self::IncompatibleProtocol,
            OwnershipRefusal::Invalid => Self::Invalid,
            OwnershipRefusal::Unavailable => Self::Unavailable,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum RenewalResult {
    Committed { expires_at_ms: i64 },
    Refused { reason: OwnershipFailure },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum HandoffResult {
    Released,
    Superseded { newer_epoch: u64 },
    Refused { reason: OwnershipFailure },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Observation {
    StopSchedule {
        agent_revision: u64,
        scheduled: bool,
    },
    DeleteSchedule {
        agent_revision: u64,
        scheduled: bool,
    },
    Renewal {
        result: RenewalResult,
    },
    Handoff {
        result: HandoffResult,
    },
    OperatorFault {
        fault: Box<FaultObservation>,
    },
}

impl Observation {
    pub fn kind(&self) -> WitnessKind {
        match self {
            Self::StopSchedule { .. } => WitnessKind::StopSchedule,
            Self::DeleteSchedule { .. } => WitnessKind::DeleteSchedule,
            Self::Renewal { .. } => WitnessKind::Renewal,
            Self::Handoff { .. } => WitnessKind::Handoff,
            Self::OperatorFault { fault } => WitnessKind::OperatorFault(fault.kind),
        }
    }

    pub fn observed_failure(&self) -> bool {
        match self {
            Self::Renewal {
                result: RenewalResult::Refused { reason },
            }
            | Self::Handoff {
                result: HandoffResult::Refused { reason },
            } => *reason != OwnershipFailure::Unavailable,
            Self::OperatorFault { fault } => {
                matches!(
                    fault.status,
                    FaultStatus::NotReached | FaultStatus::CleanupFailed
                )
            }
            _ => false,
        }
    }

    pub(super) fn unavailable(&self) -> bool {
        matches!(
            self,
            Self::Renewal {
                result: RenewalResult::Refused {
                    reason: OwnershipFailure::Unavailable
                }
            } | Self::Handoff {
                result: HandoffResult::Refused {
                    reason: OwnershipFailure::Unavailable
                }
            }
        ) || matches!(self, Self::OperatorFault { fault } if fault.status == FaultStatus::Unavailable)
    }

    pub(super) fn valid(&self, authority: Option<Authority>) -> bool {
        match self {
            Self::StopSchedule { agent_revision, .. }
            | Self::DeleteSchedule { agent_revision, .. } => safe_positive(*agent_revision),
            Self::Renewal {
                result: RenewalResult::Committed { expires_at_ms },
            } => authority.is_some() && u64::try_from(*expires_at_ms).is_ok_and(safe_positive),
            Self::Handoff {
                result: HandoffResult::Superseded { newer_epoch },
            } => {
                safe_positive(*newer_epoch)
                    && authority.is_some_and(|owner| *newer_epoch > owner.epoch)
            }
            Self::Renewal { .. } | Self::Handoff { .. } => authority.is_some(),
            Self::OperatorFault { fault } => {
                [&fault.fault_id, &fault.scope_ref, &fault.fixture_ref]
                    .into_iter()
                    .all(|id| opaque_id(id))
                    && fault.outcome_code.as_deref().is_none_or(opaque_id)
                    && fault.begin.valid()
                    && fault.end.as_ref().is_none_or(Stamp::valid)
            }
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservationReceipt {
    pub context: WitnessContext,
    pub observed_at: Stamp,
    pub authority: Option<Authority>,
    pub observation: Observation,
}

/// A sanitized result reached under a specific private, build-checked plan.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectedObservation {
    candidate_sha: String,
    plan_digest: Digest,
    request_digest: Digest,
    resource_digest: Digest,
    authority: Option<Authority>,
    observation: Observation,
}

impl SelectedObservation {
    #[cfg(feature = "controls")]
    pub(crate) fn capture(plan_digest: Digest, observation: &QualificationObservation) -> Self {
        let (authority, outcome) = hook_outcome(observation);
        Self {
            candidate_sha: observation.candidate_sha().to_owned(),
            plan_digest,
            request_digest: Digest(observation.context().digest()),
            resource_digest: Digest(observation.context().agent_digest()),
            authority,
            observation: outcome,
        }
    }

    pub fn plan_digest(&self) -> Digest {
        self.plan_digest
    }

    pub(super) fn receipt(
        &self,
        context: &WitnessContext,
        at: &Stamp,
    ) -> Result<ObservationReceipt, WitnessError> {
        if context.source != Source::QualificationHook {
            return Err(WitnessError::SourceMismatch);
        }
        if self.candidate_sha != context.scope.candidate_sha {
            return Err(WitnessError::CandidateMismatch);
        }
        if self.request_digest != context.scope.request_digest
            || self.resource_digest != context.scope.resource_digest
            || context.scope.lineage_digest.is_some()
            || context.scope.effect_digest.is_some()
        {
            return Err(WitnessError::ScopeMismatch);
        }
        if matches!(self.observation, Observation::OperatorFault { .. }) {
            return Err(WitnessError::KindMismatch);
        }
        Ok(ObservationReceipt {
            context: context.clone(),
            observed_at: at.clone(),
            authority: self.authority,
            observation: self.observation.clone(),
        })
    }
}

impl ObservationReceipt {
    /// Attach a sealed hook observation to independently recorded source metadata.
    #[cfg(feature = "controls")]
    pub(super) fn from_hook(
        context: &WitnessContext,
        observation: &QualificationObservation,
        at: &Stamp,
    ) -> Result<Self, WitnessError> {
        if context.source != Source::QualificationHook {
            return Err(WitnessError::SourceMismatch);
        }
        if observation.candidate_sha() != context.scope.candidate_sha {
            return Err(WitnessError::CandidateMismatch);
        }
        let selected = observation.context();
        if Digest(selected.digest()) != context.scope.request_digest
            || Digest(selected.agent_digest()) != context.scope.resource_digest
        {
            return Err(WitnessError::ScopeMismatch);
        }
        // The hook exposes Agent and request digests. An independent observer
        // supplies lineage and physical effect identity.
        if context.scope.lineage_digest.is_some() || context.scope.effect_digest.is_some() {
            return Err(WitnessError::ScopeMismatch);
        }
        let (authority, observation) = hook_outcome(observation);
        Ok(Self {
            context: context.clone(),
            observed_at: at.clone(),
            authority,
            observation,
        })
    }

    pub(super) fn structurally_valid(&self) -> bool {
        self.context.scope.valid()
            && opaque_id(&self.context.source_ref)
            && self.observed_at.valid()
            && self.authority.is_none_or(Authority::valid)
            && self.observation.valid(self.authority)
    }
}

#[cfg(feature = "controls")]
fn hook_outcome(observation: &QualificationObservation) -> (Option<Authority>, Observation) {
    let (owner, outcome) = match observation.outcome() {
        QualificationOutcome::Control {
            operation,
            schedule,
            owner,
        } => {
            let agent_revision = schedule.agent_revision;
            let scheduled = schedule.effect == ScheduleEffect::Scheduled;
            let observation = match operation {
                ControlOperation::Stop => Observation::StopSchedule {
                    agent_revision,
                    scheduled,
                },
                ControlOperation::Delete => Observation::DeleteSchedule {
                    agent_revision,
                    scheduled,
                },
            };
            (owner, observation)
        }
        QualificationOutcome::Renewal { owner, result } => (
            Some(owner),
            Observation::Renewal {
                result: match result {
                    Ok(expires_at_ms) => RenewalResult::Committed { expires_at_ms },
                    Err(reason) => RenewalResult::Refused {
                        reason: reason.into(),
                    },
                },
            },
        ),
        QualificationOutcome::Handoff { owner, result } => (
            Some(owner),
            Observation::Handoff {
                result: match result {
                    Ok(Settlement::Released) => HandoffResult::Released,
                    Ok(Settlement::Superseded { newer_epoch }) => {
                        HandoffResult::Superseded { newer_epoch }
                    }
                    Err(reason) => HandoffResult::Refused {
                        reason: reason.into(),
                    },
                },
            },
        ),
    };
    let authority = owner.map(|OwnerObservation { digest, epoch }| Authority {
        owner_digest: Digest(digest),
        epoch,
        operation_fence: None,
        runtime_generation: None,
    });
    (authority, outcome)
}
