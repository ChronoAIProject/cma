use cma_core_store::agent_command_worker_store::AgentCommandWorkerStore as _;
use crate::agent_command_worker::{AgentCommandExecution, AgentCommandWorker};
use cma_conversation_domain::command_attempt::CommandAttempt;
use cma_conversation_domain::command_preparation_error::CommandPreparationError;
use cma_conversation_domain::command_readiness::CommandReadiness;
use cma_core_store::agent_command_worker_store::finish_command_work_page;
use layer2_core::sandbox::agent_io::AgentCommandPolicy as _;
use super::*;
use std::time::SystemTime;

#[tokio::test]
async fn work_discovery_validates_lookahead_and_keeps_blocked_commands_in_stable_pages() {
    let (store, agent, parent) = fixture(AgentStatus::Paused).await;
    let a = reserve_command_fixture(&store, &agent, &parent, "a", AgentCommand::message("a")).await;
    let b = reserve_command_fixture(&store, &agent, &parent, "b", AgentCommand::message("b")).await;
    let first = store
        .command_work_page(&PageRequest::new(1, None).unwrap())
        .await
        .unwrap();
    assert_eq!(first.items.len(), 1);
    let second = store
        .command_work_page(&PageRequest::new(1, first.next.clone()).unwrap())
        .await
        .unwrap();
    assert_eq!(second.items.len(), 1);
    assert!(second.next.is_none());
    assert_ne!(first.items[0].receipt, second.items[0].receipt);
    let mut ordered = vec![a, b];
    ordered.sort_by(|a, b| {
        a.receipt
            .envelope
            .command_id
            .cmp(&b.receipt.envelope.command_id)
    });
    ordered[1].receipt.envelope.request_fingerprint = "bad".into();
    assert_eq!(
        finish_command_work_page(ordered, &PageRequest::new(1, None).unwrap()),
        Err(CommandLedgerError::Corrupt)
    );
    assert!(store.agent_log(&agent.id, 0, 10).await.unwrap().is_empty());
}

struct AttachmentUnavailable;

#[async_trait::async_trait]
impl AgentCommandExecution for AttachmentUnavailable {
    async fn check_queued(&self, _: &AdmittedAgentCommand) -> CommandReadiness {
        CommandReadiness::Ready
    }
    async fn prepare_queued(
        &self,
        _: &AdmittedAgentCommand,
    ) -> Result<(), CommandPreparationError> {
        Ok(())
    }
    async fn execute(&self, _: &AdmittedAgentCommand) -> CommandAttempt {
        CommandAttempt::RetryAttachment
    }
}

#[tokio::test]
async fn retry_attachment_uses_bounded_controls_and_wakeable_ui_fallback() {
    let (store, mut agent, parent) = fixture(AgentStatus::Working).await;
    let expected_revision = agent.revision;
    agent.conversation.active_turn = Some(1);
    agent.revision += 1;
    store
        .save_agent(expected_revision, agent.clone())
        .await
        .unwrap();
    let control = reserve_command_fixture(
        &store,
        &agent,
        &parent,
        "interrupt",
        AgentCommand::Interrupt,
    )
    .await;
    let worker = AgentCommandWorker::new(
        store.clone(),
        Arc::new(AttachmentUnavailable),
        "control-retry".into(),
    )
    .unwrap();
    let delay = worker
        .run_scheduled(&control.receipt.envelope.command_id)
        .await
        .unwrap();
    assert!(
        delay >= Duration::from_millis(500) && delay <= Duration::from_secs(1),
        "control RetryAttachment must not hot-spin with Duration::ZERO, got {delay:?}"
    );
    let released = store
        .get_command(&control.receipt.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    assert!(released.work.lease.is_none());
    let discovery = worker
        .discover_scheduled(&PageRequest::new(10, None).unwrap())
        .await
        .unwrap();
    assert_eq!(discovery.page.items.len(), 1);
    assert_eq!(
        discovery.page.items[0].id,
        control.receipt.envelope.command_id
    );
    assert_eq!(
        discovery.page.items[0].turn_wait_agent.as_ref(),
        Some(&agent.id),
        "a queued Interrupt must wake when its own receiver is published"
    );

    let (store, ready_agent, parent) = fixture(AgentStatus::Ready).await;
    let ui_message = reserve_command_fixture(
        &store,
        &ready_agent,
        &parent,
        "ui-msg",
        AgentCommand::message("hello from ui"),
    )
    .await;
    assert_eq!(
        ui_message.receipt.envelope.source.kind,
        AgentSourceKind::UserInterface
    );
    let worker = AgentCommandWorker::new(
        store.clone(),
        Arc::new(AttachmentUnavailable),
        "ui-retry".into(),
    )
    .unwrap();
    let delay = worker
        .run_scheduled(&ui_message.receipt.envelope.command_id)
        .await
        .unwrap();
    assert_eq!(delay, Duration::from_secs(5));

    let discovery = worker
        .discover_scheduled(&PageRequest::new(10, None).unwrap())
        .await
        .unwrap();
    assert_eq!(discovery.page.items.len(), 1);
    assert_eq!(
        discovery.page.items[0].turn_wait_agent,
        Some(ready_agent.id)
    );
}

#[tokio::test]
async fn discover_scheduled_tracks_wait_agent_for_first_message_commands() {
    let (store, agent, parent) = fixture(AgentStatus::Starting).await;
    let mut reservation = super::super::ledger_tests::reservation(&agent, &parent, "onboarding");
    reservation.envelope.source = AgentCommandSource {
        kind: AgentSourceKind::Onboarding,
        reference: "op-onboarding".into(),
    };
    reservation.envelope.command = AgentCommand::message("first onboarding prompt");
    reservation.envelope.request_fingerprint = reservation.envelope.command.fingerprint().unwrap();
    reservation.admitted_at = layer2_core::now_rfc3339();
    reservation.queue_deadline = "9999-12-31T23:59:59Z".into();
    store.reserve_command(reservation).await.unwrap();
    let worker = AgentCommandWorker::new(
        store,
        Arc::new(AttachmentUnavailable),
        "onboarding-discover".into(),
    )
    .unwrap();
    let discovery = worker
        .discover_scheduled(&PageRequest::new(10, None).unwrap())
        .await
        .unwrap();
    assert_eq!(discovery.page.items.len(), 1);
    assert_eq!(discovery.page.items[0].turn_wait_agent, Some(agent.id));
}

#[tokio::test]
async fn expired_interrupt_fails_visibly_at_queue_deadline_preserving_pending_recovery() {
    let (store, mut agent, parent) = fixture(AgentStatus::Working).await;
    let expected_revision = agent.revision;
    agent.conversation.active_turn = Some(1);
    agent.revision += 1;
    store
        .save_agent(expected_revision, agent.clone())
        .await
        .unwrap();
    let now = SystemTime::now();
    let mut reservation = super::super::ledger_tests::reservation(&agent, &parent, "int-exp");
    reservation.envelope.command = AgentCommand::Interrupt;
    reservation.envelope.request_fingerprint = AgentCommand::Interrupt.fingerprint().unwrap();
    reservation.response_id = None;
    reservation.admitted_at = layer2_core::rfc3339_at(now - Duration::from_secs(10));
    reservation.queue_deadline = layer2_core::rfc3339_at(now - Duration::from_secs(1));
    let CommandReservationResult::Created(admitted) =
        store.reserve_command(reservation).await.unwrap()
    else {
        panic!("expected new interrupt reservation");
    };
    let id = admitted.receipt.envelope.command_id.clone();

    let worker = AgentCommandWorker::new(
        store.clone(),
        Arc::new(AttachmentUnavailable),
        "expired-interrupt".into(),
    )
    .unwrap();
    let delay = worker.run_scheduled(&id).await.unwrap();
    assert_eq!(delay, Duration::ZERO);

    let failed = store.get_command(&id).await.unwrap().unwrap();
    assert_eq!(failed.status, AgentResponseStatus::Failed);
    assert_eq!(
        failed.work.failure.as_ref().map(|f| f.code),
        Some(CommandFailureCode::QueueTimeout)
    );
    assert!(failed.work.dispatch.is_none());
    assert!(failed.work.lease.is_none());
    let after = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(after.status, AgentStatus::Working);
    assert_eq!(after.conversation.active_turn, Some(1));
    assert_eq!(after, agent);
    assert!(!store
        .agent_log(&agent.id, 0, 100)
        .await
        .unwrap()
        .iter()
        .any(|entry| matches!(
            entry.kind,
            AgentLogKind::TurnInterrupted { .. }
                | AgentLogKind::TurnCompleted { .. }
                | AgentLogKind::TurnFailed { .. }
        )));
}

struct ExpiringAttachment {
    wait: Duration,
}

#[async_trait::async_trait]
impl AgentCommandExecution for ExpiringAttachment {
    async fn check_queued(&self, _: &AdmittedAgentCommand) -> CommandReadiness {
        CommandReadiness::Ready
    }
    async fn prepare_queued(
        &self,
        _: &AdmittedAgentCommand,
    ) -> Result<(), CommandPreparationError> {
        Ok(())
    }
    async fn execute(&self, _: &AdmittedAgentCommand) -> CommandAttempt {
        tokio::time::sleep(self.wait).await;
        CommandAttempt::RetryAttachment
    }
}

#[tokio::test]
async fn retry_attachment_crossing_queue_deadline_rejects_interrupt_with_queue_timeout() {
    let (store, mut agent, parent) = fixture(AgentStatus::Working).await;
    let expected_revision = agent.revision;
    agent.conversation.active_turn = Some(1);
    agent.revision += 1;
    store
        .save_agent(expected_revision, agent.clone())
        .await
        .unwrap();

    let now = SystemTime::now();
    let mut reservation =
        super::super::ledger_tests::reservation(&agent, &parent, "int-cross-deadline");
    reservation.envelope.command = AgentCommand::Interrupt;
    reservation.envelope.request_fingerprint = AgentCommand::Interrupt.fingerprint().unwrap();
    reservation.response_id = None;
    reservation.admitted_at = layer2_core::rfc3339_at(now);
    reservation.queue_deadline = layer2_core::rfc3339_at(now + Duration::from_secs(1));
    let CommandReservationResult::Created(admitted) =
        store.reserve_command(reservation).await.unwrap()
    else {
        panic!("expected new interrupt reservation");
    };
    let id = admitted.receipt.envelope.command_id.clone();

    let worker = AgentCommandWorker::new(
        store.clone(),
        Arc::new(ExpiringAttachment {
            wait: Duration::from_millis(1_150),
        }),
        "crossing-deadline".into(),
    )
    .unwrap();
    let delay = worker.run_scheduled(&id).await.unwrap();
    assert_eq!(delay, Duration::ZERO);

    let failed = store.get_command(&id).await.unwrap().unwrap();
    assert_eq!(failed.status, AgentResponseStatus::Failed);
    assert_eq!(
        failed.work.failure.as_ref().map(|f| f.code),
        Some(CommandFailureCode::QueueTimeout)
    );
    assert!(failed.work.dispatch.is_none());
    assert!(failed.work.lease.is_none());
    let after = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(after.status, AgentStatus::Working);
    assert_eq!(after.conversation.active_turn, Some(1));
}
