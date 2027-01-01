use super::*;
use crate::sandbox::agent_io::AgentCommandPolicy as _;
use crate::AgentId;
use layer3_adapter::ConversationInput;
use std::sync::Mutex;

struct UnavailableOnce {
    inner: Arc<Execution>,
    checks: AtomicUsize,
    entered: Notify,
}

#[async_trait::async_trait]
impl AgentCommandExecution for UnavailableOnce {
    async fn check_queued(&self, command: &AdmittedAgentCommand) -> CommandReadiness {
        if self.checks.fetch_add(1, Ordering::SeqCst) == 0 {
            self.entered.notify_one();
            CommandReadiness::Retry
        } else {
            self.inner.check_queued(command).await
        }
    }

    async fn prepare_queued(
        &self,
        command: &AdmittedAgentCommand,
    ) -> Result<(), CommandPreparationError> {
        self.inner.prepare_queued(command).await
    }

    async fn execute(&self, command: &AdmittedAgentCommand) -> CommandAttempt {
        self.inner.execute(command).await
    }
}

#[tokio::test(start_paused = true)]
async fn interrupt_rechecks_transient_readiness_before_expiry_and_dispatches_once() {
    use super::super::ledger_tests::{record, reservation};
    let (store, ready, parent) = fixture(AgentStatus::Ready).await;
    let (sender, inputs) = recording_sender(Ok(()));
    let operations = AgentOperationService::new(
        store.clone(),
        TestRuntimeRegistry::new(full_capabilities(), sender),
    );
    operations
        .send_message(&owner(), &ready.id, "original".into())
        .await
        .unwrap();
    let agent = store.get_agent(&ready.id).await.unwrap().unwrap();
    let mut stop = reservation(&agent, &parent, "stop");
    stop.envelope.command = AgentCommand::Interrupt;
    stop.envelope.request_fingerprint = stop.envelope.command.fingerprint().unwrap();
    stop.response_id = None;
    let now = std::time::SystemTime::now();
    stop.admitted_at = crate::rfc3339_at(now);
    stop.queue_deadline = crate::rfc3339_at(now + Duration::from_secs(5));
    let command = record(store.reserve_command(stop).await.unwrap());
    let id = &command.receipt.envelope.command_id;
    let execution = Execution::new(store.clone(), operations, Behavior::Execute);
    let workers = ["one", "two", "three", "four"].map(|holder| {
        let transient = Arc::new(UnavailableOnce {
            inner: execution.clone(),
            checks: AtomicUsize::new(0),
            entered: Notify::new(),
        });
        AgentCommandWorker::new(store.clone(), transient, holder.into()).unwrap()
    });
    let scan = || futures_util::future::join_all(workers.iter().map(|w| w.run_scheduled(id)));
    let delay = Duration::from_millis(500);
    assert_eq!(scan().await, vec![Ok(delay); workers.len()]);
    assert_eq!(store.get_command(id).await.unwrap().unwrap(), command);
    tokio::time::advance(delay).await;
    for result in scan().await {
        result.unwrap();
    }
    let bound = store.get_command(id).await.unwrap().unwrap();
    assert_eq!(bound.receipt, command.receipt);
    assert_eq!(bound.queue_deadline, command.queue_deadline);
    assert_eq!(
        bound.work.dispatch.unwrap().turn_sequence,
        agent.conversation.active_turn.unwrap()
    );
    assert_eq!(execution.attempts.load(Ordering::SeqCst), 1);
    assert!(matches!(
        &inputs.lock().unwrap()[..],
        [_, ConversationInput::Cancel]
    ));
}

#[tokio::test(start_paused = true)]
async fn scheduled_retries_release_the_slot_without_caching_authority_or_claims() {
    for status in [AgentStatus::Ready, AgentStatus::Paused] {
        let (store, agent, parent) = fixture(status).await;
        let admitted = admit(
            &store,
            &agent,
            &parent,
            "scheduled-retry",
            AgentCommand::message("preserve this queued message"),
        )
        .await;
        let (sender, inputs) = recording_sender(Ok(()));
        let operations = AgentOperationService::new(
            store.clone(),
            TestRuntimeRegistry::new(full_capabilities(), sender),
        );
        let inner = Execution::new(store.clone(), operations.clone(), Behavior::Execute);
        let execution: Arc<dyn AgentCommandExecution> = if status == AgentStatus::Ready {
            Arc::new(UnavailableOnce {
                inner,
                checks: AtomicUsize::new(0),
                entered: Notify::new(),
            })
        } else {
            inner
        };
        let worker = AgentCommandWorker::new(store.clone(), execution, "scheduled".into()).unwrap();
        let id = &admitted.receipt.envelope.command_id;
        let started = tokio::time::Instant::now();
        let cooldown = tokio::time::timeout(Duration::from_millis(1), worker.run_scheduled(id))
            .await
            .expect("retry pacing must not occupy the worker slot")
            .unwrap();
        let expected_cooldown = if status == AgentStatus::Ready {
            Duration::from_secs(15)
        } else {
            Duration::from_secs(1)
        };
        assert_eq!(cooldown, expected_cooldown);
        assert_eq!(tokio::time::Instant::now(), started);
        assert_eq!(store.get_command(id).await.unwrap(), Some(admitted.clone()));
        assert!(inputs.lock().unwrap().is_empty());

        // A later attempt obtains fresh authority even when no cooldown elapsed
        // (for example, because the process restarted).
        let revoked = Execution::new(store.clone(), operations, Behavior::Refuse);
        assert_eq!(
            revoked.worker("restart").run_scheduled(id).await.unwrap(),
            Duration::ZERO
        );
        let current = store.get_command(id).await.unwrap().unwrap();
        assert_eq!(current.receipt, admitted.receipt);
        assert_eq!(current.queue_deadline, admitted.queue_deadline);
        assert_eq!(
            current.work.failure.unwrap().code,
            CommandFailureCode::AuthorityRevoked
        );
        assert!(current.work.lease.is_none());
        assert!(current.work.dispatch.is_none());
        assert!(inputs.lock().unwrap().is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn transient_authority_preserves_receipt_and_retries_after_bounded_pacing() {
    let (store, agent, parent) = fixture(AgentStatus::Ready).await;
    let admitted = admit(
        &store,
        &agent,
        &parent,
        "retry",
        AgentCommand::message("one"),
    )
    .await;
    let (sender, inputs) = recording_sender(Ok(()));
    let operations = AgentOperationService::new(
        store.clone(),
        TestRuntimeRegistry::new(full_capabilities(), sender),
    );
    let inner = Execution::new(store.clone(), operations, Behavior::Execute);
    let execution = Arc::new(UnavailableOnce {
        inner,
        checks: AtomicUsize::new(0),
        entered: Notify::new(),
    });
    let worker =
        AgentCommandWorker::new(store.clone(), execution.clone(), "original".into()).unwrap();
    let id = admitted.receipt.envelope.command_id.clone();
    let run_id = id.clone();
    let task = tokio::spawn(async move { worker.run_one(&run_id).await });
    execution.entered.notified().await;
    tokio::task::yield_now().await;
    assert_eq!(
        store.get_command(&id).await.unwrap(),
        Some(admitted.clone())
    );
    assert!(inputs.lock().unwrap().is_empty());
    tokio::time::advance(Duration::from_secs(14)).await;
    assert!(!task.is_finished());
    tokio::time::advance(Duration::from_secs(1)).await;
    task.await.unwrap().unwrap();
    assert_eq!(execution.checks.load(Ordering::SeqCst), 1);
    let a = AgentCommandWorker::new(store.clone(), execution.clone(), "restart".into()).unwrap();
    let b = AgentCommandWorker::new(store.clone(), execution.clone(), "replica".into()).unwrap();
    let (a, b) = tokio::join!(a.run_one(&id), b.run_one(&id));
    a.unwrap();
    b.unwrap();
    let current = store.get_command(&id).await.unwrap().unwrap();
    assert_eq!(current.receipt, admitted.receipt);
    assert_eq!(current.queue_deadline, admitted.queue_deadline);
    assert!(current.work.failure.is_none());
    assert_eq!(inputs.lock().unwrap().len(), 1);
    assert!(execution.checks.load(Ordering::SeqCst) > 1);
}

#[tokio::test(start_paused = true)]
async fn cancellation_of_waiting_preparation_keeps_work_queued_and_rechecks_revocation() {
    let (store, agent, parent) = fixture(AgentStatus::Paused).await;
    let admitted = admit(
        &store,
        &agent,
        &parent,
        "paused",
        AgentCommand::message("one"),
    )
    .await;
    let (sender, inputs) = recording_sender(Ok(()));
    let operations = AgentOperationService::new(
        store.clone(),
        TestRuntimeRegistry::new(full_capabilities(), sender),
    );
    let execution = Execution::new(store.clone(), operations.clone(), Behavior::Execute);
    let worker = execution.worker("waiting");
    let id = admitted.receipt.envelope.command_id.clone();
    let run_id = id.clone();
    let task = tokio::spawn(async move { worker.run_one(&run_id).await });
    while execution.preparations.load(Ordering::SeqCst) == 0 {
        tokio::task::yield_now().await;
    }
    tokio::time::advance(Duration::from_millis(500)).await;
    assert!(!task.is_finished());
    assert_eq!(
        store.get_command(&id).await.unwrap(),
        Some(admitted.clone())
    );
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    let revoked = Execution::new(store.clone(), operations, Behavior::Refuse);
    revoked.worker("restart").run_one(&id).await.unwrap();
    let current = store.get_command(&id).await.unwrap().unwrap();
    assert_eq!(current.receipt, admitted.receipt);
    assert_eq!(current.queue_deadline, admitted.queue_deadline);
    assert_eq!(
        current.work.failure.unwrap().code,
        CommandFailureCode::AuthorityRevoked
    );
    assert!(current.work.dispatch.is_none());
    assert!(current.work.lease.is_none());
    assert!(inputs.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn unclaimed_pacing_is_capped_by_the_original_queue_deadline() {
    use super::super::ledger_tests::{record, reservation};
    let (store, agent, parent) = fixture(AgentStatus::Paused).await;
    let mut submission = reservation(&agent, &parent, "short-deadline");
    submission.admitted_at = crate::now_rfc3339();
    submission.queue_deadline =
        crate::rfc3339_at(std::time::SystemTime::now() + Duration::from_secs(3));
    let admitted = record(store.reserve_command(submission).await.unwrap());
    let (sender, inputs) = recording_sender(Ok(()));
    let operations = AgentOperationService::new(
        store.clone(),
        TestRuntimeRegistry::new(full_capabilities(), sender),
    );
    let execution = Execution::new(store.clone(), operations, Behavior::Execute);
    let worker = execution.worker("deadline");
    let id = admitted.receipt.envelope.command_id.clone();
    let run_id = id.clone();
    let task = tokio::spawn(async move { worker.run_one(&run_id).await });
    while execution.preparations.load(Ordering::SeqCst) == 0 {
        tokio::task::yield_now().await;
    }
    tokio::time::advance(Duration::from_secs(3)).await;
    tokio::task::yield_now().await;
    assert!(task.is_finished());
    task.await.unwrap().unwrap();
    assert_eq!(store.get_command(&id).await.unwrap(), Some(admitted));
    assert!(inputs.lock().unwrap().is_empty());
}

struct RecoveringAttachment {
    store: Arc<InMemorySandboxStore>,
    target: AgentId,
    sender: AgentRuntimeInputSender,
    available: std::sync::atomic::AtomicBool,
    recoveries: AtomicUsize,
}

#[async_trait::async_trait]
impl AgentRuntimeRegistry for RecoveringAttachment {
    async fn resolve(
        &self,
        target: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        if target.agent_id == self.target && !self.available.load(Ordering::SeqCst) {
            return Err(AgentRuntimeError::NotFound);
        }
        Ok(AgentRuntimeConnection {
            capabilities: full_capabilities(),
            input: self.sender.clone(),
        })
    }

    async fn recover_missing_attachment(&self, target: &AgentRuntimeTarget) {
        use crate::sandbox::store::AgentConnectionRecoveryCandidate;
        self.recoveries.fetch_add(1, Ordering::SeqCst);
        let current = self
            .store
            .get_agent(&target.agent_id)
            .await
            .unwrap()
            .unwrap();
        let candidate = AgentConnectionRecoveryCandidate::from_agent(&current).unwrap();
        assert_eq!(candidate.conversation_id, target.conversation_id);
        assert_eq!(candidate.runtime_generation, target.runtime_generation);
    }

    async fn fence(&self, _: &AgentId, _: u64) -> Result<(), AgentRuntimeError> {
        Ok(())
    }
}

#[tokio::test]
async fn pending_attachment_releases_claim_waits_and_dispatches_original_or_expires() {
    use super::super::ledger_tests::{record, reservation};
    for completes in [true, false] {
        let (store, agent, parent) = fixture(AgentStatus::Ready).await;
        let mut submission = reservation(&agent, &parent, "attachment-recovery");
        submission.envelope.source.kind = AgentSourceKind::Api;
        submission.admitted_at = crate::now_rfc3339();
        submission.queue_deadline = crate::rfc3339_at(
            std::time::SystemTime::now() + Duration::from_secs(if completes { 60 } else { 3 }),
        );
        let original = record(store.reserve_command(submission).await.unwrap());
        let id = &original.receipt.envelope.command_id;
        let (sender, inputs) = recording_sender(Ok(()));
        let runtime = Arc::new(RecoveringAttachment {
            store: store.clone(),
            target: agent.id.clone(),
            sender,
            available: false.into(),
            recoveries: 0.into(),
        });
        let operations = AgentOperationService::new(store.clone(), runtime.clone());
        let execution = Execution::new(store.clone(), operations, Behavior::Execute);
        let worker = execution.worker("original");
        let deadline = std::time::UNIX_EPOCH
            + Duration::from_secs(crate::seconds_from_rfc3339(&original.queue_deadline).unwrap());
        let fallback = || {
            deadline
                .duration_since(std::time::SystemTime::now())
                .unwrap_or_default()
                .min(Duration::from_secs(5))
        };
        let before = fallback();
        let delay = worker.run_scheduled(id).await.unwrap();
        assert!((fallback()..=before).contains(&delay));
        let queued = store.get_command(id).await.unwrap().unwrap();
        assert_eq!(queued.receipt, original.receipt);
        assert_eq!(queued.queue_deadline, original.queue_deadline);
        assert!(queued.work.lease.is_none() && queued.work.dispatch.is_none());
        assert_eq!(queued.status, AgentResponseStatus::Queued);
        let pending = store.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(pending, agent);
        assert!(inputs.lock().unwrap().is_empty());
        assert_eq!(runtime.recoveries.load(Ordering::SeqCst), 1);

        let successor = execution.worker("successor");
        for attempt in 1_u64..=2 {
            let before = fallback();
            let delay = successor.run_scheduled(id).await.unwrap();
            assert!((fallback()..=before).contains(&delay));
            let current = store.get_command(id).await.unwrap().unwrap();
            assert_eq!(current.revision, queued.revision + attempt * 2);
            let mut expected = queued.clone();
            expected.revision = current.revision;
            assert_eq!(current, expected);
        }
        let queued = store.get_command(id).await.unwrap().unwrap();
        assert_eq!(execution.attempts.load(Ordering::SeqCst), 3);
        assert_eq!(runtime.recoveries.load(Ordering::SeqCst), 3);

        if completes {
            // Another ready Agent can use the same execution slot while this
            // command remains unclaimed and its own attachment is pending.
            let mut other = agent.clone();
            other.id = AgentId("agt_other_ready".into());
            other.worktree_id = crate::WorktreeId("wkt_other_ready".into());
            other.creation_key = "manual:other".into();
            store.create_agent(other.clone()).await.unwrap();
            let unrelated = admit(
                &store,
                &other,
                &parent,
                "unrelated",
                AgentCommand::message("ready"),
            )
            .await;
            successor
                .run_scheduled(&unrelated.receipt.envelope.command_id)
                .await
                .unwrap();
            assert_eq!(inputs.lock().unwrap().len(), 1);
            assert_eq!(store.get_command(id).await.unwrap(), Some(queued.clone()));

            // Represent the recovery worker's completed publication: the
            // same conversation and generation now have an available sender.
            assert_eq!(
                store.get_agent(&agent.id).await.unwrap(),
                Some(pending.clone())
            );
            runtime.available.store(true, Ordering::SeqCst);
            let competing = execution.worker("other-successor");
            let (a, b) = tokio::join!(successor.run_scheduled(id), competing.run_scheduled(id));
            a.unwrap();
            b.unwrap();
            let current = store.get_command(id).await.unwrap().unwrap();
            assert_eq!(current.receipt, original.receipt);
            assert!(current.work.dispatch.is_some());
            assert_eq!(inputs.lock().unwrap().len(), 2);
            assert_eq!(
                store
                    .agent_log(&agent.id, 0, 20)
                    .await
                    .unwrap()
                    .iter()
                    .filter(|entry| matches!(entry.kind, AgentLogKind::TurnStarted { .. }))
                    .count(),
                1
            );
            successor.run_scheduled(id).await.unwrap();
            assert_eq!(inputs.lock().unwrap().len(), 2);
        } else {
            tokio::time::sleep(Duration::from_secs(3)).await;
            assert_eq!(successor.run_scheduled(id).await.unwrap(), Duration::ZERO);
            let current = store.get_command(id).await.unwrap().unwrap();
            assert_eq!(current.receipt, original.receipt);
            assert_eq!(current.queue_deadline, original.queue_deadline);
            assert_eq!(
                current.work.failure.unwrap().code,
                CommandFailureCode::QueueTimeout
            );
            assert!(current.work.dispatch.is_none() && current.work.lease.is_none());
            assert!(inputs.lock().unwrap().is_empty());
            assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(pending));
        }
    }
}

#[tokio::test]
async fn attachment_retry_never_releases_a_bound_dispatch_or_lost_claim() {
    for behavior in [
        Behavior::AttachmentRetryAfterBinding,
        Behavior::AttachmentRetryAfterLeaseLoss,
    ] {
        let bound = matches!(behavior, Behavior::AttachmentRetryAfterBinding);
        let (store, agent, parent) = fixture(AgentStatus::Ready).await;
        let original = admit(
            &store,
            &agent,
            &parent,
            "attachment-race",
            AgentCommand::message("one"),
        )
        .await;
        let id = &original.receipt.envelope.command_id;
        let (sender, inputs) = recording_sender(Ok(()));
        let operations = AgentOperationService::new(
            store.clone(),
            TestRuntimeRegistry::new(full_capabilities(), sender),
        );
        let execution = Execution::new(store.clone(), operations, behavior);
        let result = execution.worker("worker").run_scheduled(id).await;
        let current = store.get_command(id).await.unwrap().unwrap();
        assert_eq!(current.receipt, original.receipt);
        if bound {
            assert_eq!(result.unwrap(), Duration::ZERO);
            assert!(current.work.dispatch.is_some());
            assert_eq!(inputs.lock().unwrap().len(), 1);
        } else {
            assert_eq!(result, Err(CommandLedgerError::StaleClaim));
            assert!(current.work.dispatch.is_none());
            assert!(inputs.lock().unwrap().is_empty());
        }
    }
}

struct OpenPermission;

#[async_trait::async_trait]
impl layer3_adapter::ConversationSettingsSupport for OpenPermission {
    async fn attach_permission_open(&self) -> bool {
        true
    }

    async fn system_prompt_supported(&self) -> bool {
        false
    }
}

struct ReplacedAttachment {
    sender: Mutex<AgentRuntimeInputSender>,
    recoveries: AtomicUsize,
}

#[async_trait::async_trait]
impl AgentRuntimeRegistry for ReplacedAttachment {
    async fn resolve(
        &self,
        _: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        Ok(AgentRuntimeConnection {
            capabilities: full_capabilities(),
            input: self.sender.lock().unwrap().clone(),
        })
    }

    async fn recover_missing_attachment(&self, _: &AgentRuntimeTarget) {
        self.recoveries.fetch_add(1, Ordering::SeqCst);
    }

    async fn fence(&self, _: &AgentId, _: u64) -> Result<(), AgentRuntimeError> {
        Ok(())
    }
}

#[tokio::test]
async fn an_unconfirmed_permission_keeps_the_message_queued_until_a_new_attachment() {
    use super::super::ledger_tests::{record, reservation};
    let (store, agent, parent) = fixture(AgentStatus::Ready).await;
    let submission = |key| {
        let mut message = reservation(&agent, &parent, key);
        message.envelope.source.kind = AgentSourceKind::Api;
        message.admitted_at = crate::now_rfc3339();
        message.queue_deadline =
            crate::rfc3339_at(std::time::SystemTime::now() + Duration::from_secs(60));
        message
    };
    let original = submission("open-permission");
    let original = record(store.reserve_command(original).await.unwrap());
    let id = &original.receipt.envelope.command_id;
    let later = record(store.reserve_command(submission("later")).await.unwrap());
    let later = &later.receipt.envelope.command_id;
    let (refusing, asked) = recording_sender(Err(AdapterError::Unavailable("no answer".into())));
    let runtime = Arc::new(ReplacedAttachment {
        sender: Mutex::new(refusing.with_settings_support(Arc::new(OpenPermission))),
        recoveries: 0.into(),
    });
    let operations = AgentOperationService::new(store.clone(), runtime.clone());
    let execution = Execution::new(store.clone(), operations, Behavior::Execute);
    let worker = execution.worker("original");

    // Nothing about the message is recorded, and the retry is paced.
    let delay = worker.run_scheduled(id).await.unwrap();
    assert!(delay > Duration::from_secs(3) && delay <= Duration::from_secs(5));
    assert!(matches!(
        asked.lock().unwrap().as_slice(),
        [ConversationInput::ConfirmPermission]
    ));
    let queued = store.get_command(id).await.unwrap().unwrap();
    assert_eq!(queued.status, AgentResponseStatus::Queued);
    assert_eq!(queued.receipt, original.receipt);
    assert_eq!(queued.queue_deadline, original.queue_deadline);
    assert!(queued.work.dispatch.is_none() && queued.work.lease.is_none());
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap(),
        Some(agent.clone())
    );
    assert_eq!(runtime.recoveries.load(Ordering::SeqCst), 1);

    // A later message does not overtake the waiting one.
    worker.run_scheduled(later).await.unwrap();
    assert!(asked
        .lock()
        .unwrap()
        .iter()
        .all(|input| matches!(input, ConversationInput::ConfirmPermission)));
    for waiting in [id, later] {
        let waiting = store.get_command(waiting).await.unwrap().unwrap();
        assert_eq!(waiting.status, AgentResponseStatus::Queued);
        assert!(waiting.work.dispatch.is_none());
    }

    // The replacement attachment settles its own permission. The original
    // message is then written once, without anyone sending it again.
    let (settled, inputs) = recording_sender(Ok(()));
    *runtime.sender.lock().unwrap() = settled;
    let refused = asked.lock().unwrap().len();
    for command in [later, id, later] {
        worker.run_scheduled(command).await.unwrap();
    }
    assert!(matches!(
        inputs.lock().unwrap().as_slice(),
        [ConversationInput::RecoverablePrompt { .. }]
    ));
    let sent = store.get_command(id).await.unwrap().unwrap();
    assert!(sent.work.dispatch.is_some());
    let later = store.get_command(later).await.unwrap().unwrap();
    assert!(later.work.dispatch.is_none());
    assert_eq!(asked.lock().unwrap().len(), refused);
}

/// Reports an open permission and tells the test when it was asked.
struct WatchedPermission(Arc<Notify>);

#[async_trait::async_trait]
impl layer3_adapter::ConversationSettingsSupport for WatchedPermission {
    async fn attach_permission_open(&self) -> bool {
        self.0.notify_one();
        true
    }

    async fn system_prompt_supported(&self) -> bool {
        false
    }
}

#[tokio::test(start_paused = true)]
async fn a_waiting_permission_is_not_written_for_a_former_attachment_or_owner() {
    use super::super::ledger_tests::{record, reservation};
    use crate::agent_ownership::{Authority, OwnershipToken, PROTOCOL_VERSION};

    for replaced in [true, false] {
        let (store, agent, parent) = fixture(AgentStatus::Ready).await;
        let mut message = reservation(&agent, &parent, "former-attachment");
        message.envelope.source.kind = AgentSourceKind::Api;
        message.admitted_at = crate::now_rfc3339();
        message.queue_deadline =
            crate::rfc3339_at(std::time::SystemTime::now() + Duration::from_secs(60));
        let message = record(store.reserve_command(message).await.unwrap());
        let id = &message.receipt.envelope.command_id;

        // An earlier input keeps the ordered writer busy.
        let former = Arc::new(Mutex::new(Vec::new()));
        let (held, release, asked) = (
            Arc::new(Notify::new()),
            Arc::new(Notify::new()),
            Arc::new(Notify::new()),
        );
        let sender = AgentRuntimeInputSender::spawn(4, {
            let (former, held, release) = (former.clone(), held.clone(), release.clone());
            move |input| {
                let earlier = matches!(input, ConversationInput::Steer(_));
                former.lock().unwrap().push(input);
                let (held, release) = (held.clone(), release.clone());
                async move {
                    if earlier {
                        held.notify_one();
                        release.notified().await;
                    }
                    Ok(())
                }
            }
        })
        .with_settings_support(Arc::new(WatchedPermission(asked.clone())));
        let earlier = tokio::spawn({
            let sender = sender.clone();
            async move {
                sender
                    .send_classified(ConversationInput::Steer(vec![]))
                    .await
            }
        });
        held.notified().await;

        let runtime = Arc::new(ReplacedAttachment {
            sender: Mutex::new(sender),
            recoveries: 0.into(),
        });
        let operations = AgentOperationService::new(store.clone(), runtime.clone());
        let execution = Execution::new(store.clone(), operations, Behavior::Execute);
        let worker = execution.worker("original");
        // Long enough to start a prompt, and shorter than either write may take.
        let lifetime = Duration::from_secs(if replaced { 600 } else { 5 });
        let owner = Authority::new(
            OwnershipToken {
                agent_id: agent.id.clone(),
                instance_id: "owner".into(),
                epoch: 1,
                protocol: PROTOCOL_VERSION,
            },
            tokio::time::Instant::now() + lifetime,
        );
        let (settled, inputs) = recording_sender(Ok(()));
        let change = async {
            asked.notified().await;
            if replaced {
                *runtime.sender.lock().unwrap() = settled;
            } else {
                tokio::time::sleep(lifetime).await;
            }
            release.notify_one();
        };
        let (result, ()) = tokio::join!(owner.run(worker.run_scheduled(id)), change);
        earlier.await.unwrap();
        assert_eq!(result.is_ok(), replaced);
        assert!(matches!(
            former.lock().unwrap().as_slice(),
            [ConversationInput::Steer(_)]
        ));
        assert!(inputs.lock().unwrap().is_empty());
        let waiting = store.get_command(id).await.unwrap().unwrap();
        assert!(waiting.work.dispatch.is_none());
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap(),
            Some(agent.clone())
        );
        if !replaced {
            continue;
        }
        assert_eq!(waiting.status, AgentResponseStatus::Queued);
        assert_eq!(runtime.recoveries.load(Ordering::SeqCst), 1);
        owner.run(worker.run_scheduled(id)).await.unwrap().unwrap();
        assert!(matches!(
            inputs.lock().unwrap().as_slice(),
            [ConversationInput::RecoverablePrompt { .. }]
        ));
        assert_eq!(former.lock().unwrap().len(), 1);
    }
}
