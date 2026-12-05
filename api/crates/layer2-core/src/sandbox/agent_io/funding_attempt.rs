use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{AdmittedAgentCommand, CommandLedgerError, CommandReservation};
use crate::ids::{AgentCommandId, AgentResponseId};
use crate::sandbox::model_credit::FundingError;

const ATTEMPT_LEASE: Duration = Duration::from_secs(15);
const RETRY_DELAY: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FundingRefusalReason {
    Unavailable,
    Insufficient,
    Unsupported,
}

impl From<FundingRefusalReason> for FundingError {
    fn from(reason: FundingRefusalReason) -> Self {
        match reason {
            FundingRefusalReason::Unavailable => Self::Unavailable,
            FundingRefusalReason::Insufficient => Self::Insufficient,
            FundingRefusalReason::Unsupported => Self::Unsupported,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FundingAdmissionRefusal {
    reason: FundingRefusalReason,
    attempt_revision: u64,
    retry_not_before: Option<SystemTime>,
}

impl FundingAdmissionRefusal {
    #[cfg(feature = "test-support")]
    pub fn for_test(reason: FundingRefusalReason) -> Self {
        Self {
            reason,
            attempt_revision: 1,
            retry_not_before: (reason == FundingRefusalReason::Unavailable)
                .then(|| SystemTime::now() + RETRY_DELAY),
        }
    }

    pub fn reason(&self) -> FundingRefusalReason {
        self.reason
    }

    pub fn attempt_revision(&self) -> u64 {
        self.attempt_revision
    }

    pub fn retry_after_seconds(&self, now: SystemTime) -> Option<u64> {
        self.retry_not_before.map(|time| {
            let delay = time.duration_since(now).unwrap_or_default();
            (delay.as_secs() + u64::from(delay.subsec_nanos() != 0)).max(1)
        })
    }
}

/// A control record identified by the hashed command scope and key. No
/// executable input, payer information, or credentials live in this ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FundingAdmissionAttempt {
    fingerprint: String,
    revision: u64,
    status: AttemptStatus,
    #[serde(default)]
    replaying_hold: bool,
    #[serde(default)]
    lease_until: Option<SystemTime>,
    #[serde(default)]
    identity: Option<(AgentCommandId, Option<AgentResponseId>)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum AttemptStatus {
    Pending,
    Recoverable,
    Refused {
        reason: FundingRefusalReason,
        retry_not_before: Option<SystemTime>,
    },
    Admitted,
}

pub enum BeginFundingAdmission {
    Started(FundingAdmissionAttempt),
    Existing(Box<AdmittedAgentCommand>),
    Refused(FundingAdmissionRefusal),
    Pending,
}

impl FundingAdmissionAttempt {
    pub fn key(request: &CommandReservation) -> String {
        format!(
            "{:x}",
            Sha256::digest(format!(
                "cma.funding-admission.v1\n{}\n{}",
                request.scope(),
                request.key_sha256
            ))
        )
    }

    pub fn start(
        current: Option<&Self>,
        request: &CommandReservation,
        now: SystemTime,
    ) -> Result<BeginFundingAdmission, CommandLedgerError> {
        let (revision, replaying_hold) = if let Some(current) = current {
            current.check_intent(request)?;
            match &current.status {
                AttemptStatus::Pending if current.lease_until.is_some_and(|until| until > now) => {
                    return Ok(BeginFundingAdmission::Pending);
                }
                // Only the atomic receipt transaction can write Admitted.
                AttemptStatus::Admitted => return Err(CommandLedgerError::Corrupt),
                AttemptStatus::Refused {
                    reason,
                    retry_not_before: Some(time),
                } if *time > now => {
                    return Ok(BeginFundingAdmission::Refused(FundingAdmissionRefusal {
                        reason: *reason,
                        attempt_revision: current.revision,
                        retry_not_before: Some(*time),
                    }));
                }
                AttemptStatus::Refused { .. }
                | AttemptStatus::Recoverable
                | AttemptStatus::Pending => {}
            }
            (
                current
                    .revision
                    .checked_add(1)
                    .ok_or(CommandLedgerError::Corrupt)?,
                matches!(
                    current.status,
                    AttemptStatus::Recoverable | AttemptStatus::Pending
                ),
            )
        } else {
            (1, false)
        };
        Ok(BeginFundingAdmission::Started(Self {
            fingerprint: request.envelope.request_fingerprint.clone(),
            revision,
            status: AttemptStatus::Pending,
            replaying_hold,
            lease_until: Some(now + ATTEMPT_LEASE),
            identity: current
                .and_then(|attempt| attempt.identity.clone())
                .or_else(|| {
                    Some((
                        request.envelope.command_id.clone(),
                        request.response_id.clone(),
                    ))
                }),
        }))
    }

    fn check_intent(&self, request: &CommandReservation) -> Result<(), CommandLedgerError> {
        if self.revision == 0 {
            return Err(CommandLedgerError::Corrupt);
        }
        if self.fingerprint != request.envelope.request_fingerprint {
            return Err(CommandLedgerError::IdempotencyConflict);
        }
        Ok(())
    }

    pub fn require_writer(
        current: Option<&Self>,
        expected: Option<&Self>,
        request: &CommandReservation,
    ) -> Result<(), CommandLedgerError> {
        if let Some(current) = current {
            current.check_intent(request)?;
        }
        match (current, expected) {
            (None, None) => Ok(()),
            (Some(current), Some(expected))
                if current == expected && current.status == AttemptStatus::Pending =>
            {
                Ok(())
            }
            _ => Err(CommandLedgerError::Unavailable),
        }
    }

    pub fn owns_pending(&self, current: Option<&Self>) -> bool {
        current == Some(self) && self.status == AttemptStatus::Pending
    }

    pub(super) fn restore_identity(&self, request: &mut CommandReservation) {
        if let Some((command_id, response_id)) = &self.identity {
            request.envelope.command_id = command_id.clone();
            request.envelope.source.reference = command_id.to_string();
            request.envelope.correlation_id = command_id.to_string();
            request.response_id = response_id.clone();
        }
    }

    pub(super) fn replaying_hold(&self) -> bool {
        self.replaying_hold
    }

    pub fn recoverable(&self) -> Self {
        Self {
            status: AttemptStatus::Recoverable,
            lease_until: None,
            ..self.clone()
        }
    }

    pub fn refused(&self, reason: FundingRefusalReason, now: SystemTime) -> Self {
        Self {
            lease_until: None,
            status: AttemptStatus::Refused {
                reason,
                retry_not_before: (reason == FundingRefusalReason::Unavailable)
                    .then_some(now + RETRY_DELAY),
            },
            ..self.clone()
        }
    }

    pub fn admitted(&self) -> Self {
        Self {
            status: AttemptStatus::Admitted,
            lease_until: None,
            ..self.clone()
        }
    }

    pub(super) fn refusal(&self) -> Option<FundingAdmissionRefusal> {
        match self.status {
            AttemptStatus::Refused {
                reason,
                retry_not_before,
            } => Some(FundingAdmissionRefusal {
                reason,
                attempt_revision: self.revision,
                retry_not_before,
            }),
            _ => None,
        }
    }
}
