use std::collections::BTreeSet;

use cma_operation_runner::fenced_timeout::turn_rules::{
    turn_delivery, turn_evidence, turn_evidence_key, turn_finish, DeliveryStep, DispatchStamp,
    EvidenceKey, FinishStep, FoldEvidence, FoldStep, LedgerDelivery,
};

use crate::sandbox::{Agent, AgentLogEntry, AgentLogKind, AgentOperationDelivery};
use crate::seconds_from_rfc3339;

use super::{
    AdmittedAgentCommand, AgentCommand, AgentResponseStatus, CommandDispatch, CommandFailure,
    CommandFailureCode, CommandLane, CommandLedgerError, CommandObservation,
};

mod certified;
pub use certified::CertifiedCommandSource;

/// A bounded streaming fold of an Agent's complete durable log. The log is the
/// recovery source after a worker crash; live fragments never establish outcome.
pub struct CommandEvidence {
    dispatch: CommandDispatch,
    message: bool,
    trigger_first: bool,
    kind: crate::sandbox::AgentOperationKind,
    cursor: u64,
    turn: Option<u64>,
    fence_seen: bool,
    turn_seen: bool,
    delivery: AgentOperationDelivery,
    status: AgentResponseStatus,
    failure: Option<CommandFailure>,
    approvals: BTreeSet<String>,
    closed_approval_scope: bool,
    prewrite_marker: Option<(u64, String)>,
    deferred_expected: Option<String>,
    deferred: Option<(u64, String)>,
    missed_interrupt: Option<Box<AgentLogEntry>>,
    sealed: bool,
}

impl CommandEvidence {
    /// Begin at an ordinary message's exact dispatch fence after the store has
    /// independently proved the immutable prefix through trusted integrity
    /// metadata. Before this fence, message evidence observes no delivery,
    /// approvals or outcome; its own TurnStarted follows the fence. Controls
    /// need the preceding active turn and must use the complete fold.
    pub fn from_trusted_message_prefix(
        command: &AdmittedAgentCommand,
    ) -> Result<Self, CommandLedgerError> {
        let mut evidence = Self::new(command)?;
        if !evidence.message
            || evidence.trigger_first
            || evidence.dispatch.operation_sequence.checked_add(1)
                != Some(evidence.dispatch.turn_sequence)
        {
            return Err(CommandLedgerError::Invalid);
        }
        evidence.cursor = evidence
            .dispatch
            .operation_sequence
            .checked_sub(1)
            .ok_or(CommandLedgerError::Corrupt)?;
        Ok(evidence)
    }

    pub fn new(command: &AdmittedAgentCommand) -> Result<Self, CommandLedgerError> {
        command.validate()?;
        let dispatch = command
            .work
            .dispatch
            .clone()
            .ok_or(CommandLedgerError::Conflict)?;
        Ok(Self {
            sealed: false,
            deferred_expected: command.receipt.envelope.continuation.as_ref().map(|_| {
                super::continuation_retry::deferred_detail(
                    &command.receipt.envelope,
                    dispatch.operation_sequence,
                    dispatch.turn_sequence,
                )
            }),
            deferred: None,
            missed_interrupt: None,
            prewrite_marker: None,
            dispatch,
            trigger_first: command.receipt.envelope.is_first_message(),
            message: matches!(
                command.receipt.envelope.command,
                AgentCommand::Message { .. }
            ),
            kind: command.receipt.envelope.command.kind(),
            cursor: 0,
            turn: None,
            fence_seen: false,
            turn_seen: false,
            delivery: AgentOperationDelivery::DispatchFenced,
            status: AgentResponseStatus::InProgress,
            failure: None,
            approvals: BTreeSet::new(),
            closed_approval_scope: false,
        })
    }

    pub fn observe(&mut self, entry: &AgentLogEntry) -> Result<(), CommandLedgerError> {
        if self.sealed
            || entry.agent_id != self.dispatch.claim.agent_id
            || self.cursor.checked_add(1) != Some(entry.seq)
            || seconds_from_rfc3339(&entry.appended_at).is_none()
        {
            return Err(CommandLedgerError::Corrupt);
        }
        self.cursor = entry.seq;
        if let AgentLogKind::TurnStarted {
            turn_sequence,
            origin_key,
            ..
        } = &entry.kind
        {
            if *turn_sequence != entry.seq {
                return Err(CommandLedgerError::Corrupt);
            }
            self.turn = Some(*turn_sequence);
            if *turn_sequence == self.dispatch.turn_sequence {
                if self.message
                    && origin_key.as_deref()
                        != Some(&format!(
                            "command:{}",
                            self.dispatch.claim.command_id.as_str()
                        ))
                {
                    return Err(CommandLedgerError::Corrupt);
                }
                self.turn_seen = true;
            }
        }
        if entry.seq == self.dispatch.operation_sequence {
            if entry.appended_at != self.dispatch.fenced_at
                || entry.kind
                    != (AgentLogKind::OperationDeliveryChanged {
                        operation_sequence: self.dispatch.operation_sequence,
                        operation: self.kind,
                        state: AgentOperationDelivery::DispatchFenced,
                    })
                || (!self.message && self.turn != Some(self.dispatch.turn_sequence))
            {
                return Err(CommandLedgerError::Corrupt);
            }
            self.fence_seen = true;
        }
        if !self.fence_seen {
            return Ok(());
        }
        match &entry.kind {
            AgentLogKind::OperationDeliveryChanged {
                operation_sequence,
                operation,
                state,
            } if *operation_sequence == self.dispatch.operation_sequence => {
                if *operation != self.kind {
                    return Err(CommandLedgerError::Corrupt);
                }
                // An ambiguous result can arrive after the terminal without
                // confirming or ruling out a write. A late confirmation
                // cannot prove an ordered miss.
                if *state != AgentOperationDelivery::RecoveryRequired {
                    self.missed_interrupt = None;
                }
                self.delivery(*state, &entry.appended_at)?;
                if *state == AgentOperationDelivery::PreWriteFailed {
                    self.prewrite_marker = Some((entry.seq, entry.appended_at.clone()));
                }
            }
            AgentLogKind::TurnCompleted { turn_sequence }
                if self.message && *turn_sequence == self.dispatch.turn_sequence =>
            {
                self.finish(AgentResponseStatus::Completed, None)?;
            }
            AgentLogKind::TurnCompleted { turn_sequence }
            | AgentLogKind::TurnFailed { turn_sequence, .. }
                if self.kind == crate::sandbox::AgentOperationKind::Interrupt
                    && *turn_sequence == self.dispatch.turn_sequence
                    && self.turn == Some(*turn_sequence)
                    && matches!(
                        self.delivery,
                        AgentOperationDelivery::WriteConfirmed
                            | AgentOperationDelivery::DispatchFenced
                            | AgentOperationDelivery::RecoveryRequired
                    ) =>
            {
                self.missed_interrupt = Some(Box::new(entry.clone()));
            }
            AgentLogKind::TurnInterrupted { turn_sequence }
                if self.message && *turn_sequence == self.dispatch.turn_sequence =>
            {
                self.finish(AgentResponseStatus::Cancelled, None)?;
            }
            AgentLogKind::TurnFailed {
                turn_sequence,
                failure,
            } if self.message && *turn_sequence == self.dispatch.turn_sequence => {
                if failure.class == super::SOURCE_DEFERRED_FAILURE
                    && self.delivery == AgentOperationDelivery::PreWriteFailed
                    && self.prewrite_marker.as_ref().is_some_and(|(seq, at)| {
                        seq.checked_add(1) == Some(entry.seq) && at == &entry.appended_at
                    })
                    && self.deferred_expected.as_ref() == Some(&failure.detail)
                {
                    self.deferred = Some((entry.seq, entry.appended_at.clone()));
                }
                self.finish(
                    AgentResponseStatus::Failed,
                    Some(CommandFailure {
                        code: self
                            .failure
                            .as_ref()
                            .map_or(CommandFailureCode::ExecutionFailed, |failure| failure.code),
                        at: entry.appended_at.clone(),
                    }),
                )?;
            }
            AgentLogKind::ApprovalRequested { approval_id, .. } if self.in_message_turn() => {
                self.approvals.insert(approval_id.clone());
                self.status = AgentResponseStatus::WaitingAction;
            }
            AgentLogKind::ApprovalResolved { approval_id, .. } if self.in_message_turn() => {
                self.approvals.remove(approval_id);
                if self.approvals.is_empty() {
                    self.status = AgentResponseStatus::InProgress;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn in_message_turn(&self) -> bool {
        self.message && !self.status.is_terminal() && self.turn == Some(self.dispatch.turn_sequence)
    }

    fn delivery(
        &mut self,
        next: AgentOperationDelivery,
        at: &str,
    ) -> Result<(), CommandLedgerError> {
        let step = turn_delivery(
            ledger_delivery(self.delivery),
            ledger_delivery(next),
            self.message,
            self.trigger_first,
            self.status.is_terminal(),
            !self.approvals.is_empty(),
        );
        if step == DeliveryStep::Corrupt {
            return Err(CommandLedgerError::Corrupt);
        }
        self.delivery = next;
        match step {
            DeliveryStep::Complete => self.finish(AgentResponseStatus::Completed, None)?,
            DeliveryStep::Wait => self.status = AgentResponseStatus::WaitingAction,
            DeliveryStep::Resume => self.status = AgentResponseStatus::InProgress,
            DeliveryStep::PreWriteFailure | DeliveryStep::RuntimeLost => self.finish(
                AgentResponseStatus::Failed,
                Some(CommandFailure {
                    code: if step == DeliveryStep::PreWriteFailure {
                        CommandFailureCode::RuntimeUnavailable
                    } else {
                        CommandFailureCode::RuntimeLost
                    },
                    at: at.into(),
                }),
            )?,
            DeliveryStep::Keep => {}
            DeliveryStep::Corrupt => return Err(CommandLedgerError::Corrupt),
        }
        Ok(())
    }

    fn finish(
        &mut self,
        status: AgentResponseStatus,
        failure: Option<CommandFailure>,
    ) -> Result<(), CommandLedgerError> {
        // Runtime retirement records interruption before the unresolved write
        // becomes RuntimeLost. Preserve that stronger uncertainty in either order.
        let lost_write = |failure: &Option<CommandFailure>| {
            failure
                .as_ref()
                .is_some_and(|failure| failure.code == CommandFailureCode::RuntimeLost)
        };
        let step = turn_finish(
            self.status.is_terminal(),
            self.status == status,
            self.status == AgentResponseStatus::Failed
                && lost_write(&self.failure)
                && status == AgentResponseStatus::Cancelled,
            self.status == AgentResponseStatus::Cancelled
                && status == AgentResponseStatus::Failed
                && lost_write(&failure),
            self.failure.is_some(),
        );
        match step {
            FinishStep::Keep => return Ok(()),
            FinishStep::Corrupt => return Err(CommandLedgerError::Corrupt),
            FinishStep::RetainFailure => self.status = status,
            FinishStep::Apply => {
                self.status = status;
                self.failure = failure;
            }
        }
        Ok(())
    }

    /// Inspect only evidence that has been validated through this Agent snapshot.
    /// Does not infer a terminal from elapsed time, runtime loss or Agent state,
    /// and never changes the command or lane. A deferred source attempt is not
    /// the logical message's terminal and requires separate retry assessment.
    pub fn verified_status(
        &self,
        command: &AdmittedAgentCommand,
        agent: &Agent,
    ) -> Result<AgentResponseStatus, CommandLedgerError> {
        command.validate()?;
        if agent.id != self.dispatch.claim.agent_id
            || agent.conversation.last_seq != self.cursor
            || !self.fence_seen
            || !self.turn_seen
            || !turn_evidence_key(
                dispatch_key(&self.dispatch),
                command.work.dispatch.as_ref().map(dispatch_key),
            )
            || command
                .work
                .observation
                .as_ref()
                .is_some_and(|observation| observation.event_cursor > self.cursor)
            || self.has_source_deferred()
        {
            return Err(CommandLedgerError::Corrupt);
        }
        Ok(self.status)
    }

    /// Verify a persisted terminal receipt against the dispatch's durable events.
    pub fn matches_terminal_observation(
        &self,
        command: &AdmittedAgentCommand,
        agent: &Agent,
    ) -> Result<bool, CommandLedgerError> {
        let status = self.verified_status(command, agent)?;
        Ok(status.is_terminal()
            && status == command.status
            && command.work.failure == self.failure
            && command
                .work
                .observation
                .as_ref()
                .is_some_and(|observation| observation.delivery == self.delivery))
    }

    /// Apply only after the snapshot's entire log was validated. Clear exactly
    /// this command's lease; a newer command may already own the Agent lane.
    pub fn apply(
        self,
        command: &mut AdmittedAgentCommand,
        lane: &mut CommandLane,
        agent: &Agent,
    ) -> Result<bool, CommandLedgerError> {
        self.apply_with_continuation_retry(command, lane, agent, false)
    }
    /// A normal end after this exact write can close a scoped Stop as failed.
    /// Never infer it from a write that arrived after the turn had ended.
    pub fn verified_missed_interrupt(
        &self,
        command: &AdmittedAgentCommand,
        agent: &Agent,
    ) -> Option<&AgentLogEntry> {
        let end = self.missed_interrupt.as_deref()?;
        (matches!(end.kind, AgentLogKind::TurnCompleted { .. })
            && self.delivery == AgentOperationDelivery::WriteConfirmed
            && agent.conversation.active_turn != Some(self.dispatch.turn_sequence)
            && self.verified_status(command, agent) == Ok(AgentResponseStatus::Completed))
        .then_some(end)
    }

    /// The ordered writer rechecks the active turn before invoking a Stop.
    /// Once that turn ends, an expired dispatch cannot authorize a new write.
    /// A previously started write remains uncertain even after retirement.
    pub fn verified_ended_interrupt(
        &self,
        command: &AdmittedAgentCommand,
        agent: &Agent,
        now: &str,
    ) -> Option<&AgentLogEntry> {
        let end = self.missed_interrupt.as_deref()?;
        let operation = agent.conversation.operation.as_ref()?;
        let lease = command.work.lease.as_ref()?;
        (operation.blocks_dispatch()
            && operation.intent.kind() == crate::sandbox::AgentOperationKind::Interrupt
            && operation.state == self.delivery
            && operation.sequence == self.dispatch.operation_sequence
            && operation.dispatch_fenced_at == self.dispatch.fenced_at
            && operation.runtime_generation == self.dispatch.runtime_generation
            && operation.turn_sequence == self.dispatch.turn_sequence
            && self.dispatch.delivery == AgentOperationDelivery::DispatchFenced
            && command.target_turn == Some(operation.turn_sequence)
            && command.status == AgentResponseStatus::InProgress
            && command.work.failure.is_none()
            && command.work.observation.as_ref().is_none_or(|observation| {
                observation.delivery == AgentOperationDelivery::DispatchFenced
                    || observation.delivery == self.delivery
            })
            && lease.claim == self.dispatch.claim
            && seconds_from_rfc3339(now)? >= seconds_from_rfc3339(&lease.expires_at)?
            && agent.status == crate::sandbox::AgentStatus::Ready
            && agent.conversation.active_turn.is_none()
            && agent.conversation.runtime_generation == Some(operation.runtime_generation)
            && self.turn == Some(operation.turn_sequence)
            && self.verified_status(command, agent) == Ok(AgentResponseStatus::InProgress))
        .then_some(end)
    }

    /// A targeted Stop retains its claim until the output publisher settles its cutoff.
    /// Transport success alone cannot advance the receipt or release the lane.
    pub fn apply_pending_interrupt(
        self,
        command: &mut AdmittedAgentCommand,
        lane: &mut CommandLane,
        agent: &Agent,
    ) -> Result<bool, CommandLedgerError> {
        if self.verified_status(command, agent)? == AgentResponseStatus::Completed {
            return Ok(false);
        }
        self.apply(command, lane, agent)
    }

    pub fn has_source_deferred(&self) -> bool {
        self.deferred.is_some()
    }
    pub fn apply_with_continuation_retry(
        mut self,
        command: &mut AdmittedAgentCommand,
        lane: &mut CommandLane,
        agent: &Agent,
        retry_authority_current: bool,
    ) -> Result<bool, CommandLedgerError> {
        let snapshot = FoldEvidence::Snapshot {
            agent: agent.id.as_str(),
            claimed_agent: self.dispatch.claim.agent_id.as_str(),
            last: agent.conversation.last_seq,
            cursor: self.cursor,
            fence_seen: self.fence_seen,
            turn_seen: self.turn_seen,
            same_dispatch: turn_evidence_key(
                dispatch_key(&self.dispatch),
                command.work.dispatch.as_ref().map(dispatch_key),
            ),
            previous: command.work.observation.as_ref().map(|row| row.event_cursor),
            closed_approval: self.closed_approval_scope,
            live: agent.status.is_live(),
            generation: agent.conversation.runtime_generation,
            dispatched_generation: self.dispatch.runtime_generation,
            terminal: self.status.is_terminal(),
            message: self.message,
            active: agent.conversation.active_turn,
            turn: self.dispatch.turn_sequence,
        };
        match turn_evidence(snapshot) {
            FoldStep::RuntimeLost => self.finish(
                AgentResponseStatus::Failed,
                Some(CommandFailure {
                    code: CommandFailureCode::RuntimeLost,
                    at: agent.updated_at.clone(),
                }),
            )?,
            FoldStep::CheckApproval => {
                // External waits must belong to this exact command and operation.
                if let Some(policy) = &agent.conversation.turn_timeout {
                    let binding = policy.binding();
                    let approval = FoldEvidence::Approval {
                        bound: binding.matches_active_turn(agent),
                        command: binding.command_id.as_str(),
                        dispatched_command: self.dispatch.claim.command_id.as_str(),
                        operation: binding.operation_sequence,
                        dispatched_operation: self.dispatch.operation_sequence,
                        waiting: policy.is_waiting_for_external_approval(),
                    };
                    if turn_evidence(approval) == FoldStep::Waiting {
                        self.status = AgentResponseStatus::WaitingAction;
                    }
                }
            }
            FoldStep::Continue => {}
            _ => return Err(CommandLedgerError::Corrupt),
        }
        let mut next = command.clone();
        next.status = self.status;
        next.work.failure = self.failure;
        next.work.observation = Some(CommandObservation {
            event_cursor: self.cursor,
            delivery: self.delivery,
        });
        let release = FoldEvidence::Release {
            terminal: self.status.is_terminal(),
            delivered: matches!(
                self.delivery,
                AgentOperationDelivery::WriteConfirmed | AgentOperationDelivery::ExecutionObserved
            ),
            same_claim: turn_evidence_key(
                EvidenceKey {
                    claim: super::worker::turn_claim(&self.dispatch.claim),
                    dispatch: None,
                },
                lane.lease.as_ref().map(|lease| EvidenceKey {
                    claim: super::worker::turn_claim(&lease.claim),
                    dispatch: None,
                }),
            ),
        };
        match turn_evidence(release) {
            FoldStep::Retain => {}
            FoldStep::ClearCommand => next.work.lease = None,
            FoldStep::ClearBoth => {
                next.work.lease = None;
                lane.lease = None;
            }
            _ => return Err(CommandLedgerError::Corrupt),
        }
        if let Some((cursor, at)) = &self.deferred {
            next.defer_source_attempt(agent, retry_authority_current, *cursor, at)?;
        }
        let publish = FoldEvidence::Publish {
            unchanged: &next == command,
            revision: command.revision,
        };
        match turn_evidence(publish) {
            FoldStep::Unchanged => return Ok(false),
            FoldStep::Write(revision) => next.revision = revision,
            _ => return Err(CommandLedgerError::Corrupt),
        }
        next.validate()?;
        *command = next;
        Ok(true)
    }
}

// formal: no decision — Borrow all fields of a retained dispatch and its claim.
fn dispatch_key(dispatch: &CommandDispatch) -> EvidenceKey<'_> {
    EvidenceKey {
        claim: super::worker::turn_claim(&dispatch.claim),
        dispatch: Some(DispatchStamp {
            sequence: dispatch.operation_sequence,
            turn: dispatch.turn_sequence,
            generation: dispatch.runtime_generation,
            fenced_at: &dispatch.fenced_at,
            delivery: ledger_delivery(dispatch.delivery),
        }),
    }
}

// formal: no decision — Carry each existing delivery tag to the corresponding ledger tag.
fn ledger_delivery(delivery: AgentOperationDelivery) -> LedgerDelivery {
    match delivery {
        AgentOperationDelivery::DispatchFenced => LedgerDelivery::DispatchFenced,
        AgentOperationDelivery::WriteConfirmed => LedgerDelivery::WriteConfirmed,
        AgentOperationDelivery::ExecutionObserved => LedgerDelivery::ExecutionObserved,
        AgentOperationDelivery::PreWriteFailed => LedgerDelivery::PreWriteFailed,
        AgentOperationDelivery::RecoveryRequired => LedgerDelivery::RecoveryRequired,
        AgentOperationDelivery::RuntimeLost => LedgerDelivery::RuntimeLost,
    }
}
