use std::collections::BTreeSet;

use cma_operation_runner::fenced_timeout::turn_rules::{
    turn_delivery, turn_evidence, turn_evidence_key, turn_finish, turn_interrupt_evidence, turn_verification,
    turn_log_matches, turn_log_observation,
    turn_resolution, turn_evidence_custody, EvidenceCustody, EvidenceCustodyPlan, InterruptObservation, BindLog, DeliveryStep, DispatchStamp, EvidenceKey, FinishFailure, FinishStatus,
    FinishStep, FoldEvidence, FoldStep, InterruptEvidence, LedgerDelivery, LogObservation, LogStep, ResolutionObservation,
    ResolutionStep, Verification, VerificationStep,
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
    // formal: open — Select the exact predecessor after constructing evidence from a validated command. Ledger and trusted prefix qualification remain separate producers. | cma_operation_runner::fenced_timeout::turn_rules::turn_evidence_custody
    pub fn from_trusted_message_prefix(
        command: &AdmittedAgentCommand,
    ) -> Result<Self, CommandLedgerError> {
        let evidence = Self::new(command)?;
        let facts = Verification::Prefix {
            message: evidence.message,
            first: evidence.trigger_first,
            sequence: evidence.dispatch.operation_sequence,
            turn: evidence.dispatch.turn_sequence,
        };
        let choice = turn_verification(facts);
        let staged = EvidenceCustody::<_, CommandLedgerError>::Prefix {
            original: evidence,
            choice,
        };
        match turn_evidence_custody(staged) {
            EvidenceCustodyPlan::Prefix { mut original, cursor } => {
                original.cursor = cursor;
                Ok(original)
            }
            EvidenceCustodyPlan::Invalid => Err(CommandLedgerError::Invalid),
            _ => Err(CommandLedgerError::Corrupt),
        }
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
        let observed = LogObservation::Entry {
            sealed: self.sealed,
            agent: entry.agent_id.as_str(),
            expected: self.dispatch.claim.agent_id.as_str(),
            cursor: self.cursor,
            sequence: entry.seq,
            valid_clock: seconds_from_rfc3339(&entry.appended_at).is_some(),
        };
        if turn_log_observation(observed) != LogStep::Advance {
            return Err(CommandLedgerError::Corrupt);
        }
        self.cursor = entry.seq;
        if let AgentLogKind::TurnStarted {
            turn_sequence,
            origin_key,
            ..
        } = &entry.kind
        {
            let observed = LogObservation::Start {
                sequence: entry.seq,
                turn: *turn_sequence,
                expected: self.dispatch.turn_sequence,
                message: self.message,
                origin: origin_key.as_deref(),
                expected_origin: &format!("command:{}", self.dispatch.claim.command_id.as_str()),
            };
            match turn_log_observation(observed) {
                LogStep::Start => self.turn = Some(*turn_sequence),
                LogStep::StartExpected => {
                    self.turn = Some(*turn_sequence);
                    self.turn_seen = true;
                }
                LogStep::BadOrigin => {
                    self.turn = Some(*turn_sequence);
                    return Err(CommandLedgerError::Corrupt);
                }
                _ => return Err(CommandLedgerError::Corrupt),
            }
        }
        let exact_log = match &entry.kind {
            AgentLogKind::OperationDeliveryChanged { operation_sequence, operation, state } => {
                turn_log_matches(BindLog::Fence {
                    sequence: *operation_sequence,
                    expected: self.dispatch.operation_sequence,
                    kind: operation.wire_tag(),
                    expected_kind: self.kind.wire_tag(),
                    fenced: *state == AgentOperationDelivery::DispatchFenced,
                })
            }
            _ => false,
        };
        let observed = LogObservation::Fence {
            sequence: entry.seq,
            expected: self.dispatch.operation_sequence,
            at: &entry.appended_at,
            fenced_at: &self.dispatch.fenced_at,
            exact_log,
            message: self.message,
            active: self.turn,
            turn: self.dispatch.turn_sequence,
        };
        match turn_log_observation(observed) {
            LogStep::Fence => self.fence_seen = true,
            LogStep::Ignore => {}
            _ => return Err(CommandLedgerError::Corrupt),
        }
        if !self.fence_seen {
            return Ok(());
        }
        match &entry.kind {
            AgentLogKind::OperationDeliveryChanged {
                operation_sequence,
                operation,
                state,
            } => {
                let observed = LogObservation::Delivery {
                    sequence: *operation_sequence,
                    expected: self.dispatch.operation_sequence,
                    kind: operation.wire_tag(),
                    expected_kind: self.kind.wire_tag(),
                    state: ledger_delivery(*state),
                };
                let step = turn_log_observation(observed);
                match step {
                    LogStep::Ignore => return Ok(()),
                    LogStep::Corrupt => return Err(CommandLedgerError::Corrupt),
                    LogStep::KeepAmbiguity => {}
                    LogStep::ApplyDelivery | LogStep::PreWrite => self.missed_interrupt = None,
                    _ => return Err(CommandLedgerError::Corrupt),
                }
                self.delivery(*state, &entry.appended_at)?;
                if step == LogStep::PreWrite {
                    self.prewrite_marker = Some((entry.seq, entry.appended_at.clone()));
                }
            }
            AgentLogKind::TurnCompleted { turn_sequence }
            | AgentLogKind::TurnInterrupted { turn_sequence }
            | AgentLogKind::TurnFailed { turn_sequence, .. } => {
                let observed = LogObservation::End {
                    turn: *turn_sequence,
                    expected: self.dispatch.turn_sequence,
                    active: self.turn,
                    message: self.message,
                    interrupt: self.kind == crate::sandbox::AgentOperationKind::Interrupt,
                    interrupted: matches!(entry.kind, AgentLogKind::TurnInterrupted { .. }),
                    failed: matches!(entry.kind, AgentLogKind::TurnFailed { .. }),
                    delivery: ledger_delivery(self.delivery),
                };
                match turn_log_observation(observed) {
                    LogStep::Complete => self.finish(AgentResponseStatus::Completed, None)?,
                    LogStep::Cancel => self.finish(AgentResponseStatus::Cancelled, None)?,
                    LogStep::Missed => self.missed_interrupt = Some(Box::new(entry.clone())),
                    LogStep::Fail => {
                        let AgentLogKind::TurnFailed { failure, .. } = &entry.kind else {
                            return Err(CommandLedgerError::Corrupt);
                        };
                        let observed = LogObservation::Deferred {
                            source: failure.class == super::SOURCE_DEFERRED_FAILURE,
                            prewrite: self.delivery == AgentOperationDelivery::PreWriteFailed,
                            prior: self.prewrite_marker.as_ref().map(|(seq, at)| (*seq, at.as_str())),
                            sequence: entry.seq,
                            at: &entry.appended_at,
                            expected: self.deferred_expected.as_deref(),
                            detail: &failure.detail,
                        };
                        if turn_log_observation(observed) == LogStep::Deferred {
                            self.deferred = Some((entry.seq, entry.appended_at.clone()));
                        }
                        let code = turn_resolution(ResolutionObservation::Failure {
                            retained: self.failure.as_ref().map(|failure| failure.code),
                            fallback: CommandFailureCode::ExecutionFailed,
                        });
                        let ResolutionStep::Record(code) = code else {
                            return Err(CommandLedgerError::Corrupt);
                        };
                        self.finish(
                            AgentResponseStatus::Failed,
                            Some(CommandFailure {
                                code,
                                at: entry.appended_at.clone(),
                            }),
                        )?;
                    }
                    LogStep::Ignore => {}
                    _ => return Err(CommandLedgerError::Corrupt),
                }
            }
            AgentLogKind::ApprovalRequested { approval_id, .. } if self.in_message_turn() => {
                self.approvals.insert(approval_id.clone());
                self.status = AgentResponseStatus::WaitingAction;
            }
            AgentLogKind::ApprovalResolved { approval_id, .. } if self.in_message_turn() => {
                self.approvals.remove(approval_id);
                let observed = ResolutionObservation::<CommandFailureCode>::Approval {
                    remaining: self.approvals.len(),
                };
                if turn_resolution(observed) == ResolutionStep::Resume {
                    self.status = AgentResponseStatus::InProgress;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn in_message_turn(&self) -> bool {
        turn_log_observation(LogObservation::Approval {
            message: self.message,
            terminal: self.status.is_terminal(),
            active: self.turn,
            turn: self.dispatch.turn_sequence,
        }) == LogStep::Approval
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
        let step = turn_finish(
            finish_status(self.status),
            finish_status(status),
            self.failure.as_ref().map(finish_failure),
            failure.as_ref().map(finish_failure),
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
    // formal: open — Authenticate the cursor and dispatch evidence after validating the actual command. Full ledger validation remains a separate producer. | cma_operation_runner::fenced_timeout::turn_rules::turn_evidence_custody
    pub fn verified_status(
        &self,
        command: &AdmittedAgentCommand,
        agent: &Agent,
    ) -> Result<AgentResponseStatus, CommandLedgerError> {
        command.validate()?;
        let facts = Verification::Status {
            agent: agent.id.as_str(),
            last: agent.conversation.last_seq,
            cursor: self.cursor,
            fence_seen: self.fence_seen,
            turn_seen: self.turn_seen,
            expected: dispatch_key(&self.dispatch),
            observed: command.work.dispatch.as_ref().map(dispatch_key),
            previous: command.work.observation.as_ref().map(|observation| observation.event_cursor),
            deferred: self.has_source_deferred(),
        };
        let inspected = EvidenceCustody::<_, CommandLedgerError>::Status {
            original: self.status,
            choice: turn_verification(facts),
        };
        if let EvidenceCustodyPlan::Verified(status) = turn_evidence_custody(inspected) {
            Ok(status)
        } else {
            Err(CommandLedgerError::Corrupt)
        }
    }

    /// Verify a persisted terminal receipt against the dispatch's durable events.
    // formal: open — Forward the verified status and compare the raw failure code, timestamp and delivery. A failed prerequisite is returned unchanged. | cma_operation_runner::fenced_timeout::turn_rules::turn_verification
    pub fn matches_terminal_observation(
        &self,
        command: &AdmittedAgentCommand,
        agent: &Agent,
    ) -> Result<bool, CommandLedgerError> {
        let status = self.verified_status(command, agent)?;
        let facts = Verification::Terminal {
            status: finish_status(status),
            stored: finish_status(command.status),
            failure: self.failure.as_ref().map(failure_pair),
            recorded: command.work.failure.as_ref().map(failure_pair),
            delivery: ledger_delivery(self.delivery),
            observation: command.work.observation.as_ref().map(|row| ledger_delivery(row.delivery)),
        };
        Ok(turn_verification(facts) == VerificationStep::Match)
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
    // formal: open — Require the exact completion before releasing the original Interrupt. Forward any verification error unchanged. Full ledger validation remains separate. | cma_operation_runner::fenced_timeout::turn_rules::turn_evidence_custody
    pub fn verified_missed_interrupt(
        &self,
        command: &AdmittedAgentCommand,
        agent: &Agent,
    ) -> Result<Option<&AgentLogEntry>, CommandLedgerError> {
        let Some(end) = self.missed_interrupt.as_deref() else {
            return Ok(None);
        };
        let evidence = InterruptEvidence::Missed {
            completed: matches!(end.kind, AgentLogKind::TurnCompleted { .. }),
            delivery: ledger_delivery(self.delivery),
            active: agent.conversation.active_turn,
            turn: self.dispatch.turn_sequence,
        };
        let selected = EvidenceCustody::<_, CommandLedgerError>::Qualified {
            source: end,
            allowed: turn_interrupt_evidence(evidence),
        };
        let EvidenceCustodyPlan::Verified(source) = turn_evidence_custody(selected) else {
            return Ok(None);
        };
        let checked = EvidenceCustody::End {
            source,
            observed: self.verified_status(command, agent).map(finish_status),
            kind: InterruptObservation::MissedWrite,
        };
        match turn_evidence_custody(checked) {
            EvidenceCustodyPlan::Verified(original) => Ok(Some(original)),
            EvidenceCustodyPlan::Refused(original) => Err(original),
            _ => Ok(None),
        }
    }

    /// The ordered writer rechecks the active turn before invoking a Stop.
    /// Once that turn ends, an expired dispatch cannot authorize a new write.
    /// A previously started write remains uncertain even after retirement.
    // formal: open — Require exact dispatch and lease expiry before using the original status. Forward any verification error unchanged. Ledger validation and clock parsing remain separate. | cma_operation_runner::fenced_timeout::turn_rules::turn_evidence_custody
    pub fn verified_ended_interrupt(
        &self,
        command: &AdmittedAgentCommand,
        agent: &Agent,
        now: &str,
    ) -> Result<Option<&AgentLogEntry>, CommandLedgerError> {
        let Some(end) = self.missed_interrupt.as_deref() else {
            return Ok(None);
        };
        let Some(operation) = agent.conversation.operation.as_ref() else {
            return Ok(None);
        };
        let Some(lease) = command.work.lease.as_ref() else {
            return Ok(None);
        };
        let evidence = InterruptEvidence::Ended {
            interrupt: operation.intent.kind() == crate::sandbox::AgentOperationKind::Interrupt,
            operation: DispatchStamp {
                sequence: operation.sequence,
                turn: operation.turn_sequence,
                generation: operation.runtime_generation,
                fenced_at: &operation.dispatch_fenced_at,
                delivery: ledger_delivery(operation.state),
            },
            retained: dispatch_stamp(&self.dispatch),
            observed: ledger_delivery(self.delivery),
            target: command.target_turn,
            status: finish_status(command.status),
            failure: command.work.failure.is_some(),
            observation: command.work.observation.as_ref().map(|item| ledger_delivery(item.delivery)),
            lease: super::worker::turn_claim(&lease.claim),
            claim: super::worker::turn_claim(&self.dispatch.claim),
            now: seconds_from_rfc3339(now),
            expiry: seconds_from_rfc3339(&lease.expires_at),
            ready: agent.status == crate::sandbox::AgentStatus::Ready,
            active: agent.conversation.active_turn,
            runtime: agent.conversation.runtime_generation,
            turn: self.turn,
        };
        let selected = EvidenceCustody::<_, CommandLedgerError>::Qualified {
            source: end,
            allowed: turn_interrupt_evidence(evidence),
        };
        let EvidenceCustodyPlan::Verified(source) = turn_evidence_custody(selected) else {
            return Ok(None);
        };
        let checked = EvidenceCustody::End {
            source,
            observed: self.verified_status(command, agent).map(finish_status),
            kind: InterruptObservation::EndedDispatch,
        };
        match turn_evidence_custody(checked) {
            EvidenceCustodyPlan::Verified(original) => Ok(Some(original)),
            EvidenceCustodyPlan::Refused(original) => Err(original),
            _ => Ok(None),
        }
    }

    /// A targeted Stop retains its claim until the output publisher settles its cutoff.
    /// Transport success alone cannot advance the receipt or release the lane.
    // formal: open — Hold a confirmed Interrupt for the output publisher. The full evidence fold and validated ledger remain separate producers. | cma_operation_runner::fenced_timeout::turn_rules::turn_evidence_custody
    pub fn apply_pending_interrupt(
        self,
        command: &mut AdmittedAgentCommand,
        lane: &mut CommandLane,
        agent: &Agent,
    ) -> Result<bool, CommandLedgerError> {
        let choice = self.verified_status(command, agent)
            .map(|status| turn_verification(Verification::Pending { status: finish_status(status) }));
        match turn_evidence_custody(EvidenceCustody::Pending { fold: self, choice }) {
            EvidenceCustodyPlan::Retain => Ok(false),
            EvidenceCustodyPlan::Apply(fold) => fold.apply(command, lane, agent),
            EvidenceCustodyPlan::Refused(error) => Err(error),
            _ => unreachable!("pending verification never selects another evidence stage"),
        }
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
            unchanged: next.same_command_as(command),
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

// formal: no decision — Carry the original response status into the terminal fold.
pub(super) fn finish_status(status: AgentResponseStatus) -> FinishStatus {
    match status {
        AgentResponseStatus::Queued => FinishStatus::Queued,
        AgentResponseStatus::InProgress => FinishStatus::InProgress,
        AgentResponseStatus::WaitingAction => FinishStatus::WaitingAction,
        AgentResponseStatus::Completed => FinishStatus::Completed,
        AgentResponseStatus::Failed => FinishStatus::Failed,
        AgentResponseStatus::Cancelled => FinishStatus::Cancelled,
    }
}

// formal: no decision — Project the exact fieldless error discriminant and retained timestamp.
fn failure_pair(failure: &CommandFailure) -> (u8, &str) {
    (failure.code as u8, &failure.at)
}

fn finish_failure(failure: &CommandFailure) -> FinishFailure {
    match failure.code {
        CommandFailureCode::RuntimeLost => FinishFailure::RuntimeLost,
        _ => FinishFailure::Other,
    }
}

// formal: no decision — Borrow all fields of a retained dispatch and its claim.
fn dispatch_key(dispatch: &CommandDispatch) -> EvidenceKey<'_> {
    EvidenceKey {
        claim: super::worker::turn_claim(&dispatch.claim),
        dispatch: Some(dispatch_stamp(dispatch)),
    }
}

// formal: no decision — Borrow the exact retained dispatch coordinates and delivery.
fn dispatch_stamp(dispatch: &CommandDispatch) -> DispatchStamp<'_> {
    DispatchStamp {
        sequence: dispatch.operation_sequence,
        turn: dispatch.turn_sequence,
        generation: dispatch.runtime_generation,
        fenced_at: &dispatch.fenced_at,
        delivery: ledger_delivery(dispatch.delivery),
    }
}

// formal: no decision — Carry each existing delivery tag to the corresponding ledger tag.
pub(in crate::sandbox) fn ledger_delivery(delivery: AgentOperationDelivery) -> LedgerDelivery {
    match delivery {
        AgentOperationDelivery::DispatchFenced => LedgerDelivery::DispatchFenced,
        AgentOperationDelivery::WriteConfirmed => LedgerDelivery::WriteConfirmed,
        AgentOperationDelivery::ExecutionObserved => LedgerDelivery::ExecutionObserved,
        AgentOperationDelivery::PreWriteFailed => LedgerDelivery::PreWriteFailed,
        AgentOperationDelivery::RecoveryRequired => LedgerDelivery::RecoveryRequired,
        AgentOperationDelivery::RuntimeLost => LedgerDelivery::RuntimeLost,
    }
}
