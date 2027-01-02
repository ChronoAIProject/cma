use cma_operation_runner::fenced_timeout::turn_rules::{
    turn_held, turn_readback, turn_refusal, HeldCommand, ReadbackPair, RefusalFacts, RefusalStep, TurnLease,
};
use serde::{Deserialize, Serialize};

use crate::ids::AgentCommandId;
use crate::sandbox::AgentOperationDelivery;
use crate::{seconds_from_rfc3339, AgentId};

use super::{AdmittedAgentCommand, AgentResponseStatus, CommandLedgerError};

const MAX_COMMAND_LEASE_SECONDS: u64 = 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandClaim {
    pub agent_id: AgentId,
    pub command_id: AgentCommandId,
    pub holder: String,
    pub fence: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandLease {
    pub claim: CommandClaim,
    pub expires_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandDispatch {
    pub claim: CommandClaim,
    pub operation_sequence: u64,
    pub turn_sequence: u64,
    pub runtime_generation: u64,
    pub fenced_at: String,
    pub delivery: AgentOperationDelivery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandFailureCode {
    QueueTimeout,
    SandboxReviveTimeout,
    AuthorityRevoked,
    AuthorityUnavailable,
    CredentialSetupRequired,
    ConnectionsRequired,
    AgentUnavailable,
    TargetTurnChanged,
    RuntimeUnavailable,
    RuntimeLost,
    ExecutionFailed,
    OwnerBudgetExhausted,
    TurnBudgetExhausted,
    BudgetUnavailable,
    PlatformBudgetExhausted,
    SessionCapacityUnavailable,
}

impl CommandFailureCode {
    /// Preserve the predecessor reader contract for new failures and default
    /// public projections. Missing prerequisites prevent execution; they do not
    /// establish revoked authority, a missing Agent, or a transient outage.
    /// Keep the precise variants for diagnostics and reading retained records.
    pub fn budget_error(self) -> Option<crate::budget::BudgetError> {
        use crate::budget::BudgetError;
        match self {
            Self::OwnerBudgetExhausted => Some(BudgetError::OwnerExhausted),
            Self::TurnBudgetExhausted => Some(BudgetError::TurnExhausted),
            Self::BudgetUnavailable => Some(BudgetError::Unavailable),
            Self::PlatformBudgetExhausted => Some(BudgetError::PlatformExhausted),
            _ => None,
        }
    }

    pub fn from_budget(reason: crate::budget::BudgetError) -> Self {
        use crate::budget::BudgetError;
        match reason {
            BudgetError::OwnerExhausted => Self::OwnerBudgetExhausted,
            BudgetError::TurnExhausted => Self::TurnBudgetExhausted,
            BudgetError::Unavailable | BudgetError::InvalidPolicy => Self::BudgetUnavailable,
            BudgetError::PlatformExhausted => Self::PlatformBudgetExhausted,
        }
    }

    pub fn legacy_code(self) -> Self {
        match self {
            Self::CredentialSetupRequired
            | Self::ConnectionsRequired
            | Self::OwnerBudgetExhausted
            | Self::TurnBudgetExhausted
            | Self::BudgetUnavailable
            | Self::PlatformBudgetExhausted
            | Self::SessionCapacityUnavailable => Self::ExecutionFailed,
            code => code,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandFailure {
    pub code: CommandFailureCode,
    pub at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandWorkState {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deferred_attempts: Vec<super::DeferredCommandAttempt>,
    pub lease: Option<CommandLease>,
    pub dispatch: Option<CommandDispatch>,
    pub failure: Option<CommandFailure>,
    #[serde(default)]
    pub observation: Option<CommandObservation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandObservation {
    pub event_cursor: u64,
    pub delivery: AgentOperationDelivery,
}

#[derive(Debug, Clone)]
pub struct CommandClaimRequest {
    pub agent_id: AgentId,
    pub holder: String,
    pub now: String,
    pub expires_at: String,
}

impl CommandClaimRequest {
    pub fn validate(&self) -> Result<(), CommandLedgerError> {
        let duration = seconds_from_rfc3339(&self.now)
            .zip(seconds_from_rfc3339(&self.expires_at))
            .and_then(|(start, end)| end.checked_sub(start));
        if self.holder.trim().is_empty()
            || self.holder.len() > 256
            || self.holder.chars().any(char::is_control)
            || !duration.is_some_and(|duration| (1..=MAX_COMMAND_LEASE_SECONDS).contains(&duration))
        {
            return Err(CommandLedgerError::Invalid);
        }
        Ok(())
    }
}

impl CommandLease {
    // formal: no decision — Borrow every retained lease coordinate and the original deadline.
    pub(in crate::sandbox) fn turn_lease(&self) -> TurnLease<'_> {
        TurnLease {
            claim: super::worker::turn_claim(&self.claim),
            expires_at: &self.expires_at,
        }
    }

    pub fn live_at(&self, now: &str) -> bool {
        seconds_from_rfc3339(now)
            .zip(seconds_from_rfc3339(&self.expires_at))
            .is_some_and(|(now, until)| now < until)
    }
}

impl AdmittedAgentCommand {
    // formal: blocked — Compare the entire observed admission receipt under the original identity. | Serde envelope and immutable receipt | turn_readback checks original coordinates and the exact typed receipt comparison. | sandbox::agent_io::worker::renew::renew_tests::settlement::changed_receipt_and_changed_inline_row_cannot_publish_a_refusal
    pub(super) fn same_receipt_as(&self, original: &Self) -> bool {
        let observed = &self.receipt;
        let expected = &original.receipt;
        turn_readback(
            ReadbackPair::Receipt {
                original: expected,
                observed,
                admitted: &expected.admitted_at,
                actual_admission: &observed.admitted_at,
                order: expected.agent_order,
                actual_order: observed.agent_order,
                cursor: expected.event_cursor,
                actual_cursor: observed.event_cursor,
            },
            |left, right| left == right,
        )
    }

    // formal: blocked — Compare the full command including queued edits, custody and observations. | Serde command, work and retained input | turn_readback checks key, target and revision before the exact typed comparison. | sandbox::agent_io::worker::renew::renew_tests::settlement::changed_receipt_and_changed_inline_row_cannot_publish_a_refusal
    pub(super) fn same_command_as(&self, original: &Self) -> bool {
        turn_readback(
            ReadbackPair::Command {
                original,
                observed: self,
                key: &original.key_sha256,
                actual_key: &self.key_sha256,
                revision: original.revision,
                actual_revision: self.revision,
                target: original.target_turn,
                actual_target: self.target_turn,
            },
            |left, right| left == right,
        )
    }

    pub fn queue_expired(&self, now: &str) -> bool {
        seconds_from_rfc3339(now)
            .zip(seconds_from_rfc3339(&self.queue_deadline))
            .is_some_and(|(now, deadline)| now >= deadline)
    }

    pub fn require_claim(&self, claim: &CommandClaim, now: &str) -> Result<(), CommandLedgerError> {
        self.validate()?;
        let record = HeldCommand {
            agent: self.receipt.envelope.agent_id.as_str(),
            command: self.receipt.envelope.command_id.as_str(),
            terminal: self.status.is_terminal(),
            lease: self.work.lease.as_ref().map(|lease| {
                (
                    super::worker::turn_claim(&lease.claim),
                    seconds_from_rfc3339(&lease.expires_at),
                )
            }),
        };
        if !turn_held(record, super::worker::turn_claim(claim), seconds_from_rfc3339(now)) {
            return Err(CommandLedgerError::StaleClaim);
        }
        Ok(())
    }

    pub fn claim(
        &mut self,
        request: &CommandClaimRequest,
        fence: u64,
    ) -> Result<CommandClaim, CommandLedgerError> {
        request.validate()?;
        if self.status != AgentResponseStatus::Queued
            || (!self.queue_expired(&request.now)
                && !self.continuation_retry_delay(&request.now).is_zero())
            || self.work.dispatch.is_some()
            || self.receipt.envelope.agent_id != request.agent_id
            || fence == 0
            || fence > i64::MAX as u64
            || self
                .work
                .lease
                .as_ref()
                .is_some_and(|lease| lease.live_at(&request.now))
        {
            return Err(CommandLedgerError::Conflict);
        }
        let claim = CommandClaim {
            agent_id: request.agent_id.clone(),
            command_id: self.receipt.envelope.command_id.clone(),
            holder: request.holder.clone(),
            fence,
        };
        self.revision = self
            .revision
            .checked_add(1)
            .ok_or(CommandLedgerError::Corrupt)?;
        self.work.lease = Some(CommandLease {
            claim: claim.clone(),
            expires_at: request.expires_at.clone(),
        });
        Ok(claim)
    }

    pub fn reject_before_dispatch(
        &mut self,
        claim: &CommandClaim,
        code: CommandFailureCode,
        now: String,
    ) -> Result<(), CommandLedgerError> {
        self.require_claim(claim, &now)?;
        let facts = RefusalFacts::Claimed {
            queued: self.status == AgentResponseStatus::Queued,
            dispatched: self.work.dispatch.is_some(),
        };
        if turn_refusal(facts) != RefusalStep::Record {
            return Err(CommandLedgerError::Conflict);
        }
        self.record_refusal(code, now)
    }

    /// Refuse waiting work without taking an execution lane. The store must
    /// atomically compare the revision, so a concurrent claim, renewal or
    /// binding always defeats this refusal. An expired lane needs no release.
    pub fn reject_unclaimed(
        &mut self,
        expected_revision: u64,
        code: CommandFailureCode,
        now: String,
    ) -> Result<(), CommandLedgerError> {
        self.validate()?;
        let facts = RefusalFacts::Unclaimed {
            valid_clock: seconds_from_rfc3339(&now).is_some(),
            expected: expected_revision,
            revision: self.revision,
            queued: self.status == AgentResponseStatus::Queued,
            dispatched: self.work.dispatch.is_some(),
            live: self.work.lease.as_ref().is_some_and(|lease| lease.live_at(&now)),
        };
        match turn_refusal(facts) {
            RefusalStep::Invalid => return Err(CommandLedgerError::Invalid),
            RefusalStep::Record => {}
            _ => return Err(CommandLedgerError::StaleClaim),
        }
        self.record_refusal(code, now)
    }

    pub fn awaiting_claim(&self, now: &str) -> bool {
        self.status == AgentResponseStatus::Queued
            && self.work.dispatch.is_none()
            && self
                .work
                .lease
                .as_ref()
                .is_none_or(|lease| !lease.live_at(now))
    }

    fn record_refusal(
        &mut self,
        code: CommandFailureCode,
        now: String,
    ) -> Result<(), CommandLedgerError> {
        let legacy = code.legacy_code();
        let facts = RefusalFacts::Record {
            timeout: code == CommandFailureCode::QueueTimeout,
            expired: self.queue_expired(&now),
            revision: self.revision,
            precise: code.budget_error().is_some()
                || code == CommandFailureCode::SessionCapacityUnavailable,
            legacy_differs: code != legacy,
        };
        let (revision, precise, warn) = match turn_refusal(facts) {
            RefusalStep::Write { revision, precise, warn } => (revision, precise, warn),
            RefusalStep::Invalid => return Err(CommandLedgerError::Invalid),
            _ => return Err(CommandLedgerError::Corrupt),
        };
        self.revision = revision;
        self.status = AgentResponseStatus::Failed;
        self.work.lease = None;
        if warn {
            tracing::warn!(
                event = "command_refusal",
                command_id = %self.receipt.envelope.command_id.as_str().chars().take(128).collect::<String>(),
                agent_id = %self.receipt.envelope.agent_id.as_str().chars().take(128).collect::<String>(),
                error_kind = ?code,
                "Command prerequisite refused"
            );
        }
        self.work.failure = Some(CommandFailure {
            // Durable stores keep refusal precision in additive sidecars.
            code: if precise { code } else { legacy },
            at: now,
        });
        Ok(())
    }
}

pub(super) fn validate_work(record: &AdmittedAgentCommand) -> Result<(), CommandLedgerError> {
    super::continuation_retry::validate_attempts(record)?;
    let work = &record.work;
    if work.observation.as_ref().is_some_and(|observation| {
        work.dispatch
            .as_ref()
            .is_none_or(|dispatch| observation.event_cursor < dispatch.operation_sequence)
    }) {
        return Err(CommandLedgerError::Corrupt);
    }
    if let Some(lease) = &work.lease {
        if lease.claim.fence == 0
            || lease.claim.holder.trim().is_empty()
            || lease.claim.agent_id != record.receipt.envelope.agent_id
            || lease.claim.command_id != record.receipt.envelope.command_id
            || seconds_from_rfc3339(&lease.expires_at).is_none()
            || record.status.is_terminal()
        {
            return Err(CommandLedgerError::Corrupt);
        }
    }
    if work.dispatch.as_ref().is_some_and(|dispatch| {
        dispatch.claim.agent_id != record.receipt.envelope.agent_id
            || dispatch.claim.command_id != record.receipt.envelope.command_id
            || dispatch.claim.fence == 0
            || dispatch.claim.holder.trim().is_empty()
            || dispatch.operation_sequence == 0
            || dispatch.turn_sequence == 0
            || dispatch.runtime_generation == 0
            || seconds_from_rfc3339(&dispatch.fenced_at).is_none()
    }) || (record.status == AgentResponseStatus::Queued
        && (work.dispatch.is_some() || work.failure.is_some()))
        || work
            .failure
            .as_ref()
            .is_some_and(|failure| seconds_from_rfc3339(&failure.at).is_none())
    {
        return Err(CommandLedgerError::Corrupt);
    }
    Ok(())
}
