use crate::sandbox::agent_io::AgentCommandPolicy as _;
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
    reconcile_error: Option<CommandLedgerError>,
    reconciliation_owner: Vec<Option<crate::agent_ownership::OwnershipToken>>,
    refusal_owner: Vec<Option<crate::agent_ownership::OwnershipToken>>,
    pub(super) releases: usize,
    read_unavailable: bool,
    joined_owners: bool,
    head_status: crate::sandbox::AgentStatus,
    handoff_after_read: Option<AdmittedAgentCommand>,
    checked: usize,
    revoked: bool,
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
                reconcile_error: None,
                reconciliation_owner: Vec::new(),
                refusal_owner: Vec::new(),
                releases: 0,
                read_unavailable: false,
                joined_owners: true,
                head_status: crate::sandbox::AgentStatus::Ready,
                handoff_after_read: None,
                checked: 0,
                revoked: false,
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
    async fn command_work_page_with_owners(
        &self,
        _: &PageRequest,
    ) -> Result<(Page<AdmittedAgentCommand>, Option<Vec<ReconciliationOwner>>), CommandLedgerError>
    {
        let state = self.state.lock().unwrap();
        Ok((
            Page {
                items: vec![state.command.clone()],
                next: None,
            },
            state.joined_owners.then(Vec::new),
        ))
    }
    async fn command_reconcile_heads(
        &self,
        agents: &[AgentId],
    ) -> Result<Vec<CommandReconcileHead>, CommandLedgerError> {
        Ok(agents
            .iter()
            .map(|id| CommandReconcileHead {
                agent_id: id.clone(),
                sandbox_id: Some(crate::SandboxId(id.as_str().into())),
                status: self.state.lock().unwrap().head_status,
                active_turn: None,
                runtime_generation: Some(1),
                last_seq: 1,
                working_without_approval: false,
            })
            .collect())
    }
    async fn reject_unclaimed_command(
        &self,
        id: &AgentCommandId,
        revision: u64,
        code: CommandFailureCode,
        now: String,
    ) -> Result<(), CommandLedgerError> {
        let mut state = self.state.lock().unwrap();
        assert_eq!(&state.command.receipt.envelope.command_id, id);
        state.refusal_owner.push(crate::agent_ownership::execution_owner());
        state.command.reject_unclaimed(revision, code, now)
    }
    async fn reconcile_command(
        &self,
        _: &AgentCommandId,
    ) -> Result<AdmittedAgentCommand, CommandLedgerError> {
        let mut s = self.state.lock().unwrap();
        s.reconciles += 1;
        s.reconciliation_owner.push(crate::agent_ownership::execution_owner());
        if let Some(error) = s.reconcile_error.take() {
            return Err(error);
        }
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
        let mut state = self.state.lock().unwrap();
        state.checked += 1;
        if state.revoked {
            CommandReadiness::Reject(CommandFailureCode::AuthorityRevoked)
        } else {
            CommandReadiness::Ready
        }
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

#[tokio::test(start_paused = true)]
async fn elapsed_runtime_attempt_requires_fresh_readback_before_settlement() {
    use std::future::Future as _;

    let origin = Instant::now();
    for published in [false, true] {
        let start = Instant::now();
        let harness = ScriptedHarness::new(Duration::ZERO, [], RenewOutcome::Ok, None);
        let worker = AgentCommandWorker::new(harness.clone(), harness.clone(), "worker".into()).unwrap();
        let id = harness.command_id();
        let mut run = Box::pin(worker.run_one(&id));
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(matches!(run.as_mut().poll(&mut context), std::task::Poll::Pending));
        for _ in 0..4 {
            tokio::time::advance(RENEW_INTERVAL).await;
            assert!(matches!(run.as_mut().poll(&mut context), std::task::Poll::Pending));
        }

        let retained = {
            let mut state = harness.state.lock().unwrap();
            if published {
                let current = &mut state.command;
                current.status = AgentResponseStatus::InProgress;
                current.work.dispatch = Some(CommandDispatch {
                    claim: current.work.lease.as_ref().unwrap().claim.clone(),
                    operation_sequence: 1,
                    turn_sequence: 1,
                    runtime_generation: 1,
                    fenced_at: now_rfc3339(),
                    delivery: AgentOperationDelivery::DispatchFenced,
                });
                current.revision += 1;
                current.validate().unwrap();
            } else {
                state.read_unavailable = true;
            }
            state.command.clone()
        };
        tokio::time::advance(ATTEMPT_BOUND - (Instant::now() - start)).await;
        let result = run.await;
        if published {
            assert_eq!(result, Ok(Duration::ZERO));
        } else {
            assert_eq!(result, Err(CommandLedgerError::Unavailable));
        }
        let state = harness.state.lock().unwrap();
        assert_eq!(state.renew_starts.len(), 4);
        assert_eq!((state.started, state.completed), (1, false));
        assert_eq!(state.releases, 0);
        assert_eq!(state.reconciles, usize::from(published));
        assert_eq!(state.command, retained);
        assert_eq!(*harness.dropped_at.lock().unwrap(), Some(start + ATTEMPT_BOUND));
    }
    assert_eq!(Instant::now() - origin, 2 * ATTEMPT_BOUND);
}

#[tokio::test(start_paused = true)]
async fn stale_continuation_reconciles_again_only_with_owner_custody() {
    use crate::agent_ownership::{
        test_support::MemoryOwnershipStore, Member, OwnershipCoordinator, PROTOCOL_VERSION,
    };

    for (configured, continuation, error) in [
        (true, true, CommandLedgerError::StaleClaim),
        (false, true, CommandLedgerError::StaleClaim),
        (true, false, CommandLedgerError::StaleClaim),
        (true, true, CommandLedgerError::NotFound),
        (true, true, CommandLedgerError::Unavailable),
    ] {
        let store = ScriptedHarness::new(Duration::ZERO, [], RenewOutcome::Ok, None);
        let worker = AgentCommandWorker::with_recheck_delay(
            store.clone(), store.clone(), "worker".into(), secs(1),
        ).unwrap();
        let owner = if configured {
            let owner = OwnershipCoordinator::register(
                Arc::new(MemoryOwnershipStore::at_fixed_time(1)),
                Member {
                    instance_id: "owner".into(),
                    protocol: PROTOCOL_VERSION,
                    relay_address: "http://owner.invalid".into(),
                    expires_at_ms: 30_000,
                    draining: false,
                    owned_agents: 0,
                    max_owned_agents: 1,
                },
            ).await.unwrap();
            Some(owner)
        } else {
            None
        };
        let worker = worker.with_ownership(owner.clone());
        let command = {
            let mut state = store.state.lock().unwrap();
            state.reconcile_error = Some(error.clone());
            let command = &mut state.command;
            let envelope = &mut command.receipt.envelope;
            if continuation {
                envelope.authorization.authority_id = "binding:fixture".into();
                envelope.authorization.grant_revision = Some(1);
                envelope.continuation = Some(ExternalEventContinuation {
                    parent_command_id: AgentCommandId::generate(),
                    parent_response_id: AgentResponseId::generate(),
                    parent_fingerprint: "a".repeat(64),
                    binding_generation: 1,
                    source_generation: None,
                    source_expires_at: crate::seconds_from_rfc3339(&command.queue_deadline).unwrap() as i64,
                    artifact_id: "artifact".into(),
                    source_proof: serde_json::json!({"source": "fixture"}),
                });
            }
            command.status = AgentResponseStatus::InProgress;
            command.work.dispatch = Some(CommandDispatch {
                claim: CommandClaim {
                    agent_id: envelope.agent_id.clone(),
                    command_id: envelope.command_id.clone(),
                    holder: "original".into(),
                    fence: 1,
                },
                operation_sequence: 1,
                turn_sequence: 2,
                runtime_generation: 1,
                fenced_at: now_rfc3339(),
                delivery: AgentOperationDelivery::DispatchFenced,
            });
            command.validate().unwrap();
            command.clone()
        };
        let result = worker.reconcile_dispatched(&store.command_id(), &command).await;
        let agent = &command.receipt.envelope.agent_id;
        let current_owner = match &owner {
            Some(owner) => owner.local(agent).await,
            None => None,
        };
        let state = store.state.lock().unwrap();
        assert_eq!(state.reconciliation_owner.first(), Some(&None));
        if configured && continuation && error == CommandLedgerError::StaleClaim {
            assert_eq!(result, Ok(secs(1)));
            assert_eq!(state.reconciles, 2);
            let current_owner = current_owner.unwrap();
            assert!(current_owner.is_current());
            assert_eq!(&current_owner.token.agent_id, agent);
            assert_eq!(state.reconciliation_owner[1].as_ref(), Some(&current_owner.token));
        } else {
            assert_eq!(state.reconciles, 1);
            assert!(current_owner.is_none());
            if error == CommandLedgerError::NotFound {
                assert_eq!(result, Ok(Duration::ZERO));
            } else {
                assert_eq!(result, Err(error));
            }
        }
        assert_eq!(state.command, command);
        assert_eq!((state.started, state.releases), (0, 0));
    }
}

#[tokio::test(start_paused = true)]
async fn foreign_owner_waits_on_reconciliation_and_first_message_refusal() {
    use crate::agent_ownership::{
        test_support::MemoryOwnershipStore, Member, OwnershipCoordinator, PROTOCOL_VERSION,
    };

    let leases = Arc::new(MemoryOwnershipStore::at_fixed_time(1));
    let register = |name: &str| OwnershipCoordinator::register(
        leases.clone(),
        Member {
            instance_id: name.into(),
            protocol: PROTOCOL_VERSION,
            relay_address: format!("http://{name}.invalid"),
            expires_at_ms: 30_000,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 1,
        },
    );
    let owner = register("owner").await.unwrap();
    let peer = register("peer").await.unwrap();
    let store = ScriptedHarness::new(Duration::ZERO, [], RenewOutcome::Ok, None);
    let id = store.command_id();
    let command = {
        let mut state = store.state.lock().unwrap();
        state.command.receipt.envelope.source.kind = AgentSourceKind::Onboarding;
        state.command.validate().unwrap();
        state.command.clone()
    };
    let agent = &command.receipt.envelope.agent_id;
    let token = owner.acquire(agent).await.unwrap().unwrap();
    let worker = AgentCommandWorker::with_recheck_delay(
        store.clone(), store.clone(), "worker".into(), secs(1),
    ).unwrap();
    let remote = worker.with_ownership(Some(peer));
    let local = worker.with_ownership(Some(owner));
    let code = CommandFailureCode::AuthorityRevoked;

    assert_eq!(remote.reject_without_dispatch(&id, &command, code).await, Ok(UNCLAIMED_RECHECK_DELAY));
    {
        let state = store.state.lock().unwrap();
        assert_eq!(state.command, command);
        assert!(state.refusal_owner.is_empty());
    }
    assert_eq!(local.reject_without_dispatch(&id, &command, code).await, Ok(Duration::ZERO));
    {
        let state = store.state.lock().unwrap();
        assert_eq!(state.refusal_owner.as_slice(), &[Some(token.token.clone())]);
        assert_eq!(state.command.receipt, command.receipt);
        assert_eq!(state.command.revision, command.revision + 1);
        assert_eq!(state.command.work.failure.as_ref().unwrap().code, code);
    }

    let continuation = {
        let mut state = store.state.lock().unwrap();
        let mut continuation = command.clone();
        let envelope = &mut continuation.receipt.envelope;
        envelope.source.kind = AgentSourceKind::Api;
        envelope.authorization.authority_id = "binding:fixture".into();
        envelope.authorization.grant_revision = Some(1);
        envelope.continuation = Some(ExternalEventContinuation {
            parent_command_id: AgentCommandId::generate(),
            parent_response_id: AgentResponseId::generate(),
            parent_fingerprint: "a".repeat(64),
            binding_generation: 1,
            source_generation: None,
            source_expires_at: crate::seconds_from_rfc3339(&continuation.queue_deadline).unwrap() as i64,
            artifact_id: "artifact".into(),
            source_proof: serde_json::json!({"source": "fixture"}),
        });
        continuation.status = AgentResponseStatus::InProgress;
        continuation.work.dispatch = Some(CommandDispatch {
            claim: CommandClaim {
                agent_id: envelope.agent_id.clone(),
                command_id: envelope.command_id.clone(),
                holder: "original".into(),
                fence: 1,
            },
            operation_sequence: 1,
            turn_sequence: 2,
            runtime_generation: 1,
            fenced_at: now_rfc3339(),
            delivery: AgentOperationDelivery::DispatchFenced,
        });
        continuation.validate().unwrap();
        let mut terminal = continuation.clone();
        terminal.status = AgentResponseStatus::Completed;
        terminal.revision += 1;
        terminal.validate().unwrap();
        state.command = terminal;
        state.reconcile_error = Some(CommandLedgerError::StaleClaim);
        continuation
    };
    assert_eq!(remote.reconcile_dispatched(&id, &continuation).await, Ok(UNCLAIMED_RECHECK_DELAY));
    assert_eq!(store.state.lock().unwrap().reconciliation_owner.as_slice(), &[None]);
    {
        let mut state = store.state.lock().unwrap();
        state.reconcile_error = Some(CommandLedgerError::StaleClaim);
        state.reconciliation_owner.clear();
    }
    assert_eq!(local.reconcile_dispatched(&id, &continuation).await, Ok(Duration::ZERO));
    let state = store.state.lock().unwrap();
    assert_eq!(state.reconciliation_owner.as_slice(), &[None, Some(token.token.clone())]);
    assert_eq!(state.command.status, AgentResponseStatus::Completed);
    assert_eq!((state.started, state.releases), (0, 0));
}

#[tokio::test(start_paused = true)]
async fn paused_revival_precedes_owner_claim_but_delivery_still_requires_the_owner() {
    use crate::agent_ownership::{
        test_support::MemoryOwnershipStore, Member, OwnershipCoordinator, PROTOCOL_VERSION,
    };
    use std::sync::atomic::{AtomicBool, Ordering};

    struct Paused {
        prepared: AtomicBool,
        harness: Arc<ScriptedHarness>,
    }
    #[async_trait::async_trait]
    impl AgentCommandExecution for Paused {
        async fn check_queued(&self, _: &AdmittedAgentCommand) -> CommandReadiness {
            if self.prepared.load(Ordering::SeqCst) {
                CommandReadiness::Ready
            } else {
                CommandReadiness::NeedsPreparation
            }
        }
        async fn prepare_queued(
            &self,
            command: &AdmittedAgentCommand,
        ) -> Result<(), CommandPreparationError> {
            assert!(command.work.lease.is_none() && command.work.dispatch.is_none());
            assert!(!self.prepared.swap(true, Ordering::SeqCst));
            Ok(())
        }
        async fn execute(&self, command: &AdmittedAgentCommand) -> CommandAttempt {
            self.harness.execute(command).await
        }
    }

    let store = Arc::new(MemoryOwnershipStore::at_fixed_time(1));
    let register = |name: &str| {
        OwnershipCoordinator::register(
            store.clone(),
            Member {
                instance_id: name.into(),
                protocol: PROTOCOL_VERSION,
                relay_address: format!("http://{name}.invalid"),
                expires_at_ms: 30_000,
                draining: false,
                owned_agents: 0,
                max_owned_agents: 1,
            },
        )
    };
    let owner = register("owner").await.unwrap();
    let h = ScriptedHarness::new(Duration::ZERO, [], RenewOutcome::Ok, Some(Duration::ZERO));
    let id = h.command_id();
    let agent = h
        .state
        .lock()
        .unwrap()
        .command
        .receipt
        .envelope
        .agent_id
        .clone();
    owner.acquire(&agent).await.unwrap().unwrap();
    let peer = register("peer").await.unwrap();
    assert!(peer.acquire(&agent).await.unwrap().is_none());
    let execution = Arc::new(Paused {
        prepared: AtomicBool::new(false),
        harness: h.clone(),
    });
    let worker = AgentCommandWorker::new(h.clone(), execution.clone(), "worker".into()).unwrap();
    let remote = worker.with_ownership(Some(peer));
    remote.run_scheduled(&id).await.unwrap();
    assert!(execution.prepared.load(Ordering::SeqCst));
    remote.run_scheduled(&id).await.unwrap();
    assert_eq!(h.state.lock().unwrap().started, 0);
    let local = worker.with_ownership(Some(owner));
    local.run_scheduled(&id).await.unwrap();
    local.run_scheduled(&id).await.unwrap();
    assert_eq!(h.state.lock().unwrap().started, 1);
}

#[tokio::test(start_paused = true)]
async fn short_local_lease_defers_bearer_check_until_prompt_can_start() {
    check_prompt_deferral(false).await;
    check_prompt_deferral(true).await;
}

async fn check_prompt_deferral(revoke: bool) {
    use crate::agent_ownership::{
        test_support::MemoryOwnershipStore, Member, OwnershipCoordinator, HEARTBEAT_INTERVAL_MS,
        PROTOCOL_VERSION,
    };
    let owner = OwnershipCoordinator::register(
        Arc::new(MemoryOwnershipStore::at_fixed_time(1)),
        Member {
            instance_id: "owner".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://owner.invalid".into(),
            expires_at_ms: 30_000,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 1,
        },
    )
    .await
    .unwrap();
    let h = ScriptedHarness::new(Duration::ZERO, [], RenewOutcome::Ok, Some(Duration::ZERO));
    let id = h.command_id();
    let agent = h
        .state
        .lock()
        .unwrap()
        .command
        .receipt
        .envelope
        .agent_id
        .clone();
    let held = owner.acquire(&agent).await.unwrap().unwrap();
    let worker = AgentCommandWorker::new(h.clone(), h.clone(), "owner".into())
        .unwrap()
        .with_ownership(Some(owner.clone()));
    let window = Duration::from_millis(HEARTBEAT_INTERVAL_MS);
    held.renew_until(Instant::now() + window).unwrap();
    for _ in 0..5 {
        assert_eq!(worker.run_scheduled(&id).await.unwrap(), window);
    }
    {
        let state = h.state.lock().unwrap();
        assert_eq!(state.checked, 0);
        assert_eq!(state.started, 0);
        assert!(state.command.work.lease.is_none());
        assert!(state.command.work.dispatch.is_none());
    }
    h.state.lock().unwrap().revoked = revoke;
    held.renew_until(Instant::now() + 2 * window).unwrap();
    worker.run_scheduled(&id).await.unwrap();
    {
        let state = h.state.lock().unwrap();
        assert_eq!(state.checked, 1);
        assert_eq!(state.started, usize::from(!revoke));
        if revoke {
            assert_eq!(
                state.command.work.failure.as_ref().unwrap().code,
                CommandFailureCode::AuthorityRevoked
            );
            assert!(state.command.work.dispatch.is_none());
        }
    }
    owner.begin_drain().await;
    let pending = ScriptedHarness::new(Duration::ZERO, [], RenewOutcome::Ok, Some(Duration::ZERO));
    let draining = AgentCommandWorker::new(pending.clone(), pending.clone(), "owner".into())
        .unwrap()
        .with_ownership(Some(owner));
    let delay = draining.run_scheduled(&pending.command_id()).await.unwrap();
    assert!(!delay.is_zero());
    assert_eq!(pending.state.lock().unwrap().checked, 0);
}

#[tokio::test(start_paused = true)]
async fn only_preferred_worker_discovers_an_unowned_live_followup() {
    use crate::agent_ownership::{
        test_support::MemoryOwnershipStore, Member, OwnershipCoordinator, PROTOCOL_VERSION,
    };
    let store = Arc::new(MemoryOwnershipStore::at_fixed_time(1));
    let h = ScriptedHarness::new(Duration::ZERO, [], RenewOutcome::Ok, Some(Duration::ZERO));
    let worker =
        AgentCommandWorker::with_recheck_delay(h.clone(), h.clone(), "fixture".into(), secs(1))
            .unwrap();
    let mut owners = Vec::new();
    for i in 0..5 {
        let owner = OwnershipCoordinator::register(
            store.clone(),
            Member {
                instance_id: format!("member-{i}"),
                protocol: PROTOCOL_VERSION,
                relay_address: format!("http://member-{i}.invalid"),
                expires_at_ms: 30_000,
                draining: false,
                owned_agents: 0,
                max_owned_agents: 16,
            },
        )
        .await
        .unwrap();
        owners.push(owner);
    }
    let page = PageRequest::new(10, None).unwrap();
    let mut selected = Vec::new();
    for owner in &owners {
        owner.maintain().await.unwrap();
        let local = worker.with_ownership(Some(owner.clone()));
        if !local
            .discover_scheduled(&page)
            .await
            .unwrap()
            .page
            .items
            .is_empty()
        {
            selected.push(local);
        }
    }
    assert_eq!(selected.len(), 1);
    let mut observed = Vec::new();
    for joined in [true, false] {
        for status in [
            crate::sandbox::AgentStatus::Starting,
            crate::sandbox::AgentStatus::Ready,
            crate::sandbox::AgentStatus::Working,
            crate::sandbox::AgentStatus::Paused,
        ] {
            {
                let mut state = h.state.lock().unwrap();
                state.joined_owners = joined;
                state.head_status = status;
            }
            for delay in [Duration::ZERO, secs(1)] {
                let worker = AgentCommandWorker::with_recheck_delay(
                    h.clone(),
                    h.clone(),
                    "fixture".into(),
                    delay,
                )
                .unwrap();
                let mut readers = 0;
                for owner in &owners {
                    let scan = worker
                        .with_ownership(Some(owner.clone()))
                        .discover_scheduled(&page)
                        .await
                        .unwrap();
                    readers += scan.page.items.len();
                }
                observed.push(readers);
            }
        }
    }
    assert_eq!(observed, [1; 16]);
    store.partition(true);
    for owner in &owners {
        let scan = worker
            .with_ownership(Some(owner.clone()))
            .discover_scheduled(&page)
            .await
            .unwrap();
        assert_eq!(scan.page.items.len(), 1);
    }
    store.partition(false);
    let unfiltered = worker.discover_scheduled(&page).await.unwrap();
    assert_eq!(unfiltered.page.items.len(), 1);
    selected[0].run_scheduled(&h.command_id()).await.unwrap();
    {
        let state = h.state.lock().unwrap();
        assert_eq!(state.checked, 1);
        assert_eq!(state.started, 1);
    }
    let id = h
        .state
        .lock()
        .unwrap()
        .command
        .receipt
        .envelope
        .agent_id
        .clone();
    let parent = crate::SandboxId(id.as_str().into());
    let holder = selected[0].ownership.as_ref().unwrap();
    assert!(holder.local(&id).await.is_some());
    assert!(!holder.defer_unowned_prompt(&id, &parent));
    tokio::time::advance(secs(30)).await;
    for owner in &owners {
        assert!(!owner.defer_unowned_prompt(&id, &parent));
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
