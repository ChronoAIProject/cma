use cma_operation_runner::fenced_timeout::turn_record_rules::{
    same_turn_command, same_turn_receipt, CommandReadback, ReceiptReadback,
};
use cma_operation_runner::fenced_timeout::turn_rules::{
    turn_held, turn_refusal, turn_retained_work, HeldCommand, RefusalFacts, RefusalStep,
    RetainedClaim, RetainedDispatch, RetainedWork, TurnLease,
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
    // formal: no decision — Pass the exact two receipts to cma_operation_runner::fenced_timeout::turn_record_rules::same_turn_receipt and compare the original typed records.
    pub(super) fn same_receipt_as(&self, original: &Self) -> bool {
        same_turn_receipt(readback_receipt(original), readback_receipt(self), |left, right| left == right)
    }

    // formal: no decision — Pass both complete commands including the live lease and any retained edit to cma_operation_runner::fenced_timeout::turn_record_rules::same_turn_command.
    pub(super) fn same_command_as(&self, original: &Self) -> bool {
        same_turn_command(readback_command(original), readback_command(self), |left, right| left == right)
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

// formal: open — Validate original deferred attempts before the live work snapshot. | cma_operation_runner::fenced_timeout::turn_rules::turn_retained_work
pub(super) fn validate_work(record: &AdmittedAgentCommand) -> Result<(), CommandLedgerError> {
    super::continuation_retry::validate_attempts(record)?;
    let work = &record.work;
    let retained = RetainedWork {
        agent: record.receipt.envelope.agent_id.as_str(),
        command: record.receipt.envelope.command_id.as_str(),
        status: super::evidence::finish_status(record.status),
        observation: work.observation.as_ref().map(|observation| observation.event_cursor),
        lease: work.lease.as_ref().map(|lease| {
            (retained_claim(&lease.claim), seconds_from_rfc3339(&lease.expires_at))
        }),
        dispatch: work.dispatch.as_ref().map(|dispatch| RetainedDispatch {
            claim: retained_claim(&dispatch.claim),
            sequence: dispatch.operation_sequence,
            turn: dispatch.turn_sequence,
            generation: dispatch.runtime_generation,
            timestamp: seconds_from_rfc3339(&dispatch.fenced_at),
        }),
        failure: work.failure.as_ref().map(|failure| seconds_from_rfc3339(&failure.at)),
    };
    if turn_retained_work(retained) {
        Ok(())
    } else {
        Err(CommandLedgerError::Corrupt)
    }
}

// formal: no decision — Borrow the four retained claim fields and trimmed holder presence.
fn retained_claim(claim: &CommandClaim) -> RetainedClaim<'_> {
    RetainedClaim {
        identity: super::worker::turn_claim(claim),
        holder_has_text: !claim.holder.trim().is_empty(),
    }
}

// formal: no decision — Borrow receipt coordinates from the same retained command for cma_operation_runner::fenced_timeout::turn_record_rules::same_turn_receipt.
fn readback_receipt(command: &AdmittedAgentCommand) -> ReceiptReadback<'_, super::AdmissionReceipt> {
    let receipt = &command.receipt;
    ReceiptReadback {
        record: receipt,
        admitted: &receipt.admitted_at,
        order: receipt.agent_order,
        cursor: receipt.event_cursor,
    }
}

// formal: no decision — Borrow the exact command and its key, revision and target for cma_operation_runner::fenced_timeout::turn_record_rules::same_turn_command.
fn readback_command(command: &AdmittedAgentCommand) -> CommandReadback<'_, AdmittedAgentCommand> {
    CommandReadback {
        record: command,
        key: &command.key_sha256,
        revision: command.revision,
        target: command.target_turn,
    }
}

#[cfg(test)]
#[test]
fn retained_readback_rejects_changed_receipt_lease_and_edit() {
    use crate::sandbox::agent_io::{
        AdmissionReceipt, AgentActor, AgentAuthorizationRevision, AgentCommand, AgentCommandEnvelope,
        AgentCommandSource, AgentOwner, AgentSourceKind, QueuedInputRevision, AGENT_IO_SCHEMA_VERSION,
    };
    use crate::SubjectId;

    let id = crate::ids::AgentCommandId("command".into());
    let agent = AgentId("agent".into());
    let record = AdmittedAgentCommand {
        receipt: AdmissionReceipt {
            envelope: AgentCommandEnvelope {
                continuation: None,
                schema_version: AGENT_IO_SCHEMA_VERSION,
                command_id: id.clone(),
                agent_id: agent.clone(),
                owner: AgentOwner::Person { subject: SubjectId::new("owner") },
                actor: AgentActor::Human { subject: SubjectId::new("owner") },
                source: AgentCommandSource { kind: AgentSourceKind::Api, reference: "test".into() },
                correlation_id: "original".into(),
                request_fingerprint: "a".repeat(64),
                authorization: AgentAuthorizationRevision {
                    replay_principal: None,
                    authority_id: "personal".into(),
                    policy_revision: 1,
                    grant_revision: None,
                },
                command: AgentCommand::message("original"),
            },
            response_id: None,
            admitted_at: "2027-01-01T01:02:03Z".into(),
            agent_order: 17,
            event_cursor: 23,
        },
        key_sha256: "b".repeat(64),
        queue_deadline: "2027-01-01T01:06:00Z".into(),
        status: AgentResponseStatus::Queued,
        revision: 11,
        target_turn: Some(7),
        queued_input: Some(QueuedInputRevision {
            schema_version: 1, command_id: id.clone(), command_revision: 2, text: "edited".into(),
        }),
        work: CommandWorkState {
            lease: Some(CommandLease {
                claim: CommandClaim { agent_id: agent, command_id: id, holder: "worker".into(), fence: 8 },
                expires_at: "2027-01-01T01:02:30Z".into(),
            }),
            ..CommandWorkState::default()
        },
    };
    assert!(record.same_receipt_as(&record));
    assert!(record.same_command_as(&record));
    let mut changed = record.clone();
    changed.receipt.admitted_at = "2027-01-01T01:02:04Z".into();
    assert!(!changed.same_receipt_as(&record));
    assert!(!changed.same_command_as(&record));
    changed = record.clone();
    changed.receipt.envelope.correlation_id = "different".into();
    assert!(!changed.same_receipt_as(&record));
    assert!(!changed.same_command_as(&record));
    for (order, cursor) in [(18, 23), (17, 24)] {
        let mut changed = record.clone();
        changed.receipt.agent_order = order;
        changed.receipt.event_cursor = cursor;
        assert!(!changed.same_receipt_as(&record));
    }
    let mut changed = record.clone();
    changed.key_sha256 = "c".repeat(64);
    assert!(!changed.same_command_as(&record));
    changed = record.clone();
    changed.revision += 1;
    assert!(!changed.same_command_as(&record));
    changed = record.clone();
    changed.target_turn = None;
    assert!(!changed.same_command_as(&record));
    changed = record.clone();
    changed.work.lease.as_mut().unwrap().claim.fence += 1;
    assert!(changed.same_receipt_as(&record));
    assert!(!changed.same_command_as(&record));
    changed = record.clone();
    changed.work.lease.as_mut().unwrap().expires_at = "2027-01-01T01:02:31Z".into();
    assert!(!changed.same_command_as(&record));
    changed = record.clone();
    changed.queued_input.as_mut().unwrap().text = "another edit".into();
    assert!(changed.same_receipt_as(&record));
    assert!(!changed.same_command_as(&record));
}
