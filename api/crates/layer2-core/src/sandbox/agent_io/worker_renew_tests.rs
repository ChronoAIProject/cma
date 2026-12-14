use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use tokio::time::Instant;

use super::super::*;
use super::*;
use crate::ids::AgentResponseId;
use crate::sandbox::AgentOperationDelivery;
use crate::{AgentId, SubjectId};

#[path = "worker_settlement_tests.rs"]
mod settlement;

#[derive(Clone)]
pub(super) enum RenewOutcome {
    Ok,
    Err(CommandLedgerError),
    DelayThen(Duration, Result<(), CommandLedgerError>),
    Gate(Arc<Mutex<Option<tokio::sync::oneshot::Receiver<()>>>>),
    Hang,
}

struct DropTracker(bool, Arc<Mutex<Option<Instant>>>);
impl Drop for DropTracker {
    fn drop(&mut self) {
        if !self.0 {
            *self.1.lock().unwrap() = Some(Instant::now());
        }
    }
}

pub(super) struct HarnessState {
    pub(super) command: AdmittedAgentCommand,
    outcomes: VecDeque<RenewOutcome>,
    pub(super) renew_starts: Vec<Instant>,
    pub(super) reconciles: usize,
    pub(super) releases: usize,
    read_unavailable: bool,
    handoff_after_read: Option<AdmittedAgentCommand>,
    started: usize,
    pub(super) completed: bool,
}

pub(super) struct ScriptedHarness {
    pub(super) state: Mutex<HarnessState>,
    claim_delay: Duration,
    exec_duration: Option<Duration>,
    fallback: RenewOutcome,
    pub(super) dropped_at: Arc<Mutex<Option<Instant>>>,
}

impl ScriptedHarness {
    pub(super) fn new(
        claim_delay: Duration,
        outcomes: impl IntoIterator<Item = RenewOutcome>,
        fallback: RenewOutcome,
        exec_duration: Option<Duration>,
    ) -> Arc<Self> {
        let now = SystemTime::now();
        let command = AgentCommand::message("durable work");
        let subject = SubjectId::new("owner");
        let admitted = AdmittedAgentCommand {
            queued_input: None,
            receipt: AdmissionReceipt {
                envelope: AgentCommandEnvelope {
                    continuation: None,
                    schema_version: AGENT_IO_SCHEMA_VERSION,
                    command_id: AgentCommandId::generate(),
                    agent_id: AgentId::generate(),
                    owner: AgentOwner::Person {
                        subject: subject.clone(),
                    },
                    actor: AgentActor::Human { subject },
                    source: AgentCommandSource {
                        kind: AgentSourceKind::Api,
                        reference: "test".into(),
                    },
                    correlation_id: "test".into(),
                    request_fingerprint: command.fingerprint().unwrap(),
                    authorization: AgentAuthorizationRevision {
                        replay_principal: None,
                        authority_id: "fixture".into(),
                        policy_revision: 1,
                        grant_revision: None,
                    },
                    command,
                },
                response_id: Some(AgentResponseId::generate()),
                admitted_at: rfc3339_at(now),
                agent_order: 1,
                event_cursor: 0,
            },
            key_sha256: "a".repeat(64),
            queue_deadline: rfc3339_at(now + secs(300)),
            status: AgentResponseStatus::Queued,
            revision: 1,
            target_turn: None,
            work: CommandWorkState::default(),
        };
        admitted.validate().unwrap();
        Arc::new(Self {
            state: Mutex::new(HarnessState {
                command: admitted,
                outcomes: outcomes.into_iter().collect(),
                renew_starts: Vec::new(),
                reconciles: 0,
                releases: 0,
                read_unavailable: false,
                handoff_after_read: None,
                started: 0,
                completed: false,
            }),
            claim_delay,
            exec_duration,
            fallback,
            dropped_at: Arc::new(Mutex::new(None)),
        })
    }

    pub(super) fn command_id(&self) -> AgentCommandId {
        self.state
            .lock()
            .unwrap()
            .command
            .receipt
            .envelope
            .command_id
            .clone()
    }
}

#[async_trait::async_trait]
impl AgentCommandStore for ScriptedHarness {
    async fn reserve_command(
        &self,
        _: CommandReservation,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }
    async fn get_command(
        &self,
        id: &AgentCommandId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        let mut state = self.state.lock().unwrap();
        if state.read_unavailable {
            return Err(CommandLedgerError::Unavailable);
        }
        let cmd = &state.command;
        let observed = (&cmd.receipt.envelope.command_id == id).then(|| cmd.clone());
        if let Some(successor) = state.handoff_after_read.take() {
            state.command = successor;
        }
        Ok(observed)
    }
    async fn get_response_command(
        &self,
        _: &AgentResponseId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        Ok(None)
    }
}

#[async_trait::async_trait]
impl AgentCommandWorkerStore for ScriptedHarness {
    async fn command_work_page(
        &self,
        _: &PageRequest,
    ) -> Result<Page<AdmittedAgentCommand>, CommandLedgerError> {
        Ok(Page {
            items: vec![],
            next: None,
        })
    }
    async fn command_reconcile_heads(
        &self,
        _: &[AgentId],
    ) -> Result<Vec<CommandReconcileHead>, CommandLedgerError> {
        Ok(vec![])
    }
    async fn reject_unclaimed_command(
        &self,
        _: &AgentCommandId,
        _: u64,
        _: CommandFailureCode,
        _: String,
    ) -> Result<(), CommandLedgerError> {
        Ok(())
    }
    async fn reconcile_command(
        &self,
        _: &AgentCommandId,
    ) -> Result<AdmittedAgentCommand, CommandLedgerError> {
        let mut s = self.state.lock().unwrap();
        s.reconciles += 1;
        Ok(s.command.clone())
    }
    async fn claim_next_command(
        &self,
        _: CommandClaimRequest,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        Ok(None)
    }
    async fn claim_observed_command(
        &self,
        request: CommandClaimRequest,
        command_id: &AgentCommandId,
        expected_revision: u64,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        if !self.claim_delay.is_zero() {
            tokio::time::sleep(self.claim_delay).await;
        }
        let mut s = self.state.lock().unwrap();
        if &s.command.receipt.envelope.command_id != command_id
            || s.command.revision != expected_revision
        {
            return Ok(None);
        }
        s.command.claim(&request, 1)?;
        Ok(Some(s.command.clone()))
    }
    async fn renew_command_claim(
        &self,
        claim: &CommandClaim,
        now: String,
        expires_at: String,
    ) -> Result<(), CommandLedgerError> {
        let outcome = {
            let mut s = self.state.lock().unwrap();
            s.renew_starts.push(Instant::now());
            s.outcomes
                .pop_front()
                .unwrap_or_else(|| self.fallback.clone())
        };
        let result = match outcome {
            RenewOutcome::Ok => Ok(()),
            RenewOutcome::Err(error) => Err(error),
            RenewOutcome::DelayThen(delay, result) => {
                tokio::time::sleep(delay).await;
                result
            }
            RenewOutcome::Gate(gate) => {
                let rx = gate.lock().unwrap().take().expect("single parked gate");
                let _ = rx.await;
                Ok(())
            }
            RenewOutcome::Hang => std::future::pending::<Result<(), CommandLedgerError>>().await,
        };
        if result.is_ok() {
            let mut s = self.state.lock().unwrap();
            s.command.require_claim(claim, &now)?;
            s.command.work.lease.as_mut().unwrap().expires_at = expires_at;
            s.command.revision += 1;
        }
        result
    }
    async fn release_command_claim(
        &self,
        claim: &CommandClaim,
        now: String,
    ) -> Result<(), CommandLedgerError> {
        let mut s = self.state.lock().unwrap();
        s.releases += 1;
        s.command.require_claim(claim, &now)?;
        s.command.work.lease = None;
        s.command.revision += 1;
        Ok(())
    }
    async fn reject_command(
        &self,
        claim: &CommandClaim,
        code: CommandFailureCode,
        now: String,
    ) -> Result<AdmittedAgentCommand, CommandLedgerError> {
        let mut state = self.state.lock().unwrap();
        state.command.reject_before_dispatch(claim, code, now)?;
        Ok(state.command.clone())
    }
}

#[async_trait::async_trait]
impl AgentCommandExecution for ScriptedHarness {
    async fn check_queued(&self, _: &AdmittedAgentCommand) -> CommandReadiness {
        CommandReadiness::Ready
    }
    async fn prepare_queued(
        &self,
        _: &AdmittedAgentCommand,
    ) -> Result<(), CommandPreparationError> {
        Ok(())
    }
    async fn execute(&self, command: &AdmittedAgentCommand) -> CommandAttempt {
        self.state.lock().unwrap().started += 1;
        let mut tracker = DropTracker(false, self.dropped_at.clone());
        match self.exec_duration {
            Some(duration) => tokio::time::sleep(duration).await,
            None => std::future::pending::<()>().await,
        }
        let mut s = self.state.lock().unwrap();
        s.command.status = AgentResponseStatus::InProgress;
        s.command.work.dispatch = Some(CommandDispatch {
            claim: command.work.lease.as_ref().unwrap().claim.clone(),
            operation_sequence: 1,
            turn_sequence: 1,
            runtime_generation: 1,
            fenced_at: now_rfc3339(),
            delivery: AgentOperationDelivery::DispatchFenced,
        });
        s.command.revision += 1;
        s.completed = true;
        tracker.0 = true;
        CommandAttempt::Finished
    }
}

struct ScenarioResult {
    completed: bool,
    reconciles: usize,
    releases: usize,
    dropped: Option<Duration>,
    renews: Vec<Duration>,
}

fn secs(value: u64) -> Duration {
    Duration::from_secs(value)
}

async fn run_scenario(
    claim_delay: Duration,
    outcomes: impl IntoIterator<Item = RenewOutcome>,
    fallback: RenewOutcome,
    exec_duration: Option<Duration>,
) -> ScenarioResult {
    let origin = Instant::now();
    let h = ScriptedHarness::new(claim_delay, outcomes, fallback, exec_duration);
    let worker = AgentCommandWorker::new(h.clone(), h.clone(), "worker".into()).expect("worker");
    worker.run_one(&h.command_id()).await.unwrap();
    let dropped = h
        .dropped_at
        .lock()
        .unwrap()
        .map(|t| t.duration_since(origin));
    let s = h.state.lock().unwrap();
    ScenarioResult {
        completed: s.completed,
        reconciles: s.reconciles,
        releases: s.releases,
        dropped,
        renews: s
            .renew_starts
            .iter()
            .map(|t| t.duration_since(origin))
            .collect(),
    }
}

#[tokio::test(start_paused = true)]
async fn transient_unavailable_renew_errors_preserve_inflight_execution_and_extend_lease() {
    let r = run_scenario(
        Duration::ZERO,
        [
            RenewOutcome::Err(CommandLedgerError::Unavailable),
            RenewOutcome::Err(CommandLedgerError::Unavailable),
            RenewOutcome::Ok,
        ],
        RenewOutcome::Ok,
        Some(secs(35)),
    )
    .await;
    assert!(r.completed && r.dropped.is_none());
    assert_eq!((r.reconciles, r.releases), (1, 0));
    assert_eq!(
        r.renews,
        vec![secs(10), secs(11), secs(12), secs(22), secs(32)]
    );
}

#[tokio::test(start_paused = true)]
async fn transient_renew_timeout_retries_after_backoff_and_recovers() {
    let r = run_scenario(
        Duration::ZERO,
        [RenewOutcome::Hang],
        RenewOutcome::Ok,
        Some(secs(35)),
    )
    .await;
    assert!(r.completed && r.dropped.is_none());
    assert_eq!((r.reconciles, r.releases), (1, 0));
    assert_eq!(r.renews, vec![secs(10), secs(16), secs(26)]);
}

#[tokio::test(start_paused = true)]
async fn definitive_claim_loss_errors_abort_execution_immediately() {
    for error in [
        CommandLedgerError::Conflict,
        CommandLedgerError::NotFound,
        CommandLedgerError::StaleClaim,
        CommandLedgerError::Corrupt,
        CommandLedgerError::KnownAborted,
        CommandLedgerError::Invalid,
    ] {
        let r = run_scenario(
            Duration::ZERO,
            [RenewOutcome::Err(error.clone())],
            RenewOutcome::Ok,
            None,
        )
        .await;
        assert!(!r.completed, "{error:?}");
        assert_eq!(r.dropped, Some(RENEW_INTERVAL), "{error:?}");
        assert_eq!(r.renews, vec![RENEW_INTERVAL]);
        assert_eq!(r.releases, 1);
    }
}

#[tokio::test(start_paused = true)]
async fn persistent_unavailable_failures_abort_strictly_before_lease_expiry() {
    let r = run_scenario(
        Duration::ZERO,
        [],
        RenewOutcome::Err(CommandLedgerError::Unavailable),
        None,
    )
    .await;
    let expected_abort = LEASE_LIFETIME - RENEW_SAFETY_MARGIN;
    assert_eq!(r.dropped, Some(expected_abort));
    assert!(expected_abort < LEASE_LIFETIME);
    assert_eq!(r.releases, 1);
    assert_eq!(r.renews.first().copied(), Some(RENEW_INTERVAL));
    assert_eq!(r.renews.last().copied(), Some(secs(26)));
    assert_eq!(r.renews.len(), 17);
}

#[tokio::test(start_paused = true)]
async fn persistent_renew_timeouts_clamp_final_attempt_to_safety_margin() {
    let r = run_scenario(
        Duration::ZERO,
        [RenewOutcome::DelayThen(
            secs(2),
            Err(CommandLedgerError::Unavailable),
        )],
        RenewOutcome::Hang,
        None,
    )
    .await;
    // 10s (+2s fail -> 12s, +1s -> 13s), 13s (+5s -> 18s, +1s -> 19s),
    // 19s (+5s -> 24s, +1s -> 25s), 25s (clamped to 2s timeout -> 27s abort).
    assert_eq!(r.dropped, Some(LEASE_LIFETIME - RENEW_SAFETY_MARGIN));
    assert_eq!(r.renews, vec![secs(10), secs(13), secs(19), secs(25)]);
    assert_eq!(r.releases, 1);
}

#[tokio::test(start_paused = true)]
async fn slow_claim_anchors_lease_window_to_pre_claim_instant() {
    let r = run_scenario(
        secs(12),
        [],
        RenewOutcome::Err(CommandLedgerError::Unavailable),
        None,
    )
    .await;
    assert_eq!(r.renews.first().copied(), Some(secs(12)));
    assert_eq!(r.dropped, Some(LEASE_LIFETIME - RENEW_SAFETY_MARGIN));
    assert_eq!(r.releases, 1);
}

#[tokio::test(start_paused = true)]
async fn slow_successful_renew_extends_lease_from_attempt_start_not_completion() {
    let r = run_scenario(
        Duration::ZERO,
        [RenewOutcome::DelayThen(secs(4), Ok(()))],
        RenewOutcome::Err(CommandLedgerError::Unavailable),
        None,
    )
    .await;
    assert_eq!(r.renews[0], secs(10));
    assert_eq!(r.renews[1], secs(20));
    assert_eq!(
        r.dropped,
        Some(secs(10) + LEASE_LIFETIME - RENEW_SAFETY_MARGIN)
    );
}

#[tokio::test(start_paused = true)]
async fn exhausted_claim_window_aborts_before_starting_execution() {
    let claim_started_at = Instant::now();
    tokio::time::advance(LEASE_LIFETIME - RENEW_SAFETY_MARGIN).await;
    let h = ScriptedHarness::new(Duration::ZERO, [], RenewOutcome::Ok, None);
    let worker = AgentCommandWorker::new(h.clone(), h.clone(), "worker".into()).expect("worker");
    let command = h.state.lock().unwrap().command.clone();
    let claim = CommandClaim {
        agent_id: command.receipt.envelope.agent_id.clone(),
        command_id: command.receipt.envelope.command_id.clone(),
        holder: "worker".into(),
        fence: 1,
    };
    assert_eq!(
        worker.drive(&command, &claim, claim_started_at, None).await,
        CommandAttempt::Retry
    );
    let s = h.state.lock().unwrap();
    assert_eq!(s.started, 0);
    assert!(s.renew_starts.is_empty());
    let mut window = LeaseWindow::from_started(claim_started_at);
    assert!(!window.record_renewal(
        claim_started_at + secs(26),
        claim_started_at + LEASE_LIFETIME
    ));
}
