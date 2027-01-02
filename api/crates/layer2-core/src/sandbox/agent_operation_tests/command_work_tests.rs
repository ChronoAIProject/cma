use crate::sandbox::agent_io::AgentCommandPolicy as _;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use layer3_adapter::ConversationInputSender;

use super::fixtures::*;
use super::ledger_tests::{record, reservation};
use crate::sandbox::agent_io::*;
use crate::sandbox::store::{AgentLogStore, AgentStore};
use crate::sandbox::*;

fn after(at: &str, seconds: u64) -> String {
    crate::rfc3339_at(
        UNIX_EPOCH + Duration::from_secs(crate::seconds_from_rfc3339(at).unwrap() + seconds),
    )
}

pub(super) fn request(agent: &Agent, holder: &str, now: &str) -> CommandClaimRequest {
    CommandClaimRequest {
        agent_id: agent.id.clone(),
        holder: holder.into(),
        now: now.into(),
        expires_at: after(now, 30),
    }
}

pub(super) async fn fixture(status: AgentStatus) -> (Arc<InMemorySandboxStore>, Agent, Sandbox) {
    let store = Arc::new(InMemorySandboxStore::default());
    let parent = seed_active_parent(&store).await;
    let agent = test_agent(status, None);
    store.create_agent(agent.clone()).await.unwrap();
    (store, agent, parent)
}

pub(super) async fn admit(
    store: &InMemorySandboxStore,
    agent: &Agent,
    parent: &Sandbox,
    key: &str,
    command: AgentCommand,
) -> AdmittedAgentCommand {
    let mut reservation = reservation(agent, parent, key);
    reservation.envelope.command = command;
    reservation.envelope.request_fingerprint = reservation.envelope.command.fingerprint().unwrap();
    reservation.admitted_at = crate::now_rfc3339();
    reservation.queue_deadline = after(&reservation.admitted_at, 300);
    record(store.reserve_command(reservation).await.unwrap())
}

#[tokio::test]
async fn competing_workers_take_one_lane_and_expiry_fences_every_old_write() {
    let (store, agent, parent) = fixture(AgentStatus::Ready).await;
    admit(&store, &agent, &parent, "one", AgentCommand::message("one")).await;
    admit(&store, &agent, &parent, "two", AgentCommand::message("two")).await;
    let now = crate::now_rfc3339();
    let (a, b) = tokio::join!(
        store.claim_next_command(request(&agent, "a", &now)),
        store.claim_next_command(request(&agent, "b", &now))
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_ne!(a.is_some(), b.is_some());
    let old = a.or(b).unwrap();
    assert_eq!(old.receipt.agent_order, 1);
    let old_claim = &old.work.lease.as_ref().unwrap().claim;
    let next_time = after(&now, 30);
    let next = store
        .claim_next_command(request(&agent, "replacement", &next_time))
        .await
        .unwrap()
        .unwrap();
    let claim = &next.work.lease.as_ref().unwrap().claim;
    assert_eq!(claim.command_id, old_claim.command_id);
    assert!(claim.fence > old_claim.fence);
    assert_eq!(
        store
            .renew_command_claim(old_claim, next_time.clone(), after(&next_time, 30))
            .await,
        Err(CommandLedgerError::StaleClaim)
    );
    assert_eq!(
        store
            .release_command_claim(old_claim, next_time.clone())
            .await,
        Err(CommandLedgerError::StaleClaim)
    );
    assert_eq!(
        store
            .reject_command(
                old_claim,
                CommandFailureCode::AuthorityRevoked,
                next_time.clone()
            )
            .await,
        Err(CommandLedgerError::StaleClaim)
    );
    store
        .renew_command_claim(claim, after(&next_time, 1), after(&next_time, 40))
        .await
        .unwrap();
    assert_eq!(
        store
            .renew_command_claim(claim, after(&next_time, 1), after(&next_time, 39))
            .await,
        Err(CommandLedgerError::Invalid)
    );
    assert_eq!(
        store
            .reject_command(claim, CommandFailureCode::QueueTimeout, next_time.clone())
            .await,
        Err(CommandLedgerError::Invalid)
    );
    store
        .reject_command(
            claim,
            CommandFailureCode::AuthorityRevoked,
            next_time.clone(),
        )
        .await
        .unwrap();
    let second = store
        .claim_next_command(request(&agent, "next", &next_time))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(second.receipt.agent_order, 2);
    assert!(second.work.lease.unwrap().claim.fence > claim.fence);
}

#[tokio::test]
async fn busy_messages_wait_while_control_keeps_its_original_turn() {
    let (store, agent, parent) = fixture(AgentStatus::Working).await;
    admit(&store, &agent, &parent, "one", AgentCommand::message("one")).await;
    let now = crate::now_rfc3339();
    assert!(store
        .claim_next_command(request(&agent, "a", &now))
        .await
        .unwrap()
        .is_none());
    let control = admit(&store, &agent, &parent, "two", AgentCommand::Interrupt).await;
    assert_eq!(control.target_turn, agent.conversation.active_turn);
    let selected = store
        .claim_next_command(request(&agent, "a", &now))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        selected.receipt.envelope.command_id,
        control.receipt.envelope.command_id
    );
    assert_eq!(selected.receipt.agent_order, 2);
}

#[tokio::test]
async fn expired_work_is_refused_without_dispatch_and_keeps_its_receipt() {
    let (store, agent, parent) = fixture(AgentStatus::Working).await;
    let mut reservation = reservation(&agent, &parent, "expired");
    reservation.queue_deadline = LATER.into();
    let admitted = record(store.reserve_command(reservation.clone()).await.unwrap());
    let selected = store
        .claim_next_command(request(&agent, "a", LATEST))
        .await
        .unwrap()
        .unwrap();
    let terminal = store
        .reject_command(
            &selected.work.lease.unwrap().claim,
            CommandFailureCode::QueueTimeout,
            LATEST.into(),
        )
        .await
        .unwrap();
    assert_eq!(terminal.status, AgentResponseStatus::Failed);
    assert_eq!(terminal.receipt, admitted.receipt);
    assert_eq!(
        record(store.reserve_command(reservation).await.unwrap()),
        terminal
    );
    assert!(store
        .claim_next_command(request(&agent, "b", LATEST))
        .await
        .unwrap()
        .is_none());
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
}

#[tokio::test]
async fn dispatch_commits_exact_command_before_runtime_input_and_cannot_be_replayed() {
    let (store, agent, parent) = fixture(AgentStatus::Ready).await;
    let admitted = admit(
        &store,
        &agent,
        &parent,
        "one",
        AgentCommand::message("Inspect this."),
    )
    .await;
    let claimed = store
        .claim_next_command(request(&agent, "a", &crate::now_rfc3339()))
        .await
        .unwrap()
        .unwrap();
    let sends = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let captured_sends = sends.clone();
    let captured = store.clone();
    let id = admitted.receipt.envelope.command_id.clone();
    let sender = ConversationInputSender::spawn(4, move |_| {
        captured_sends.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let store = captured.clone();
        let id = id.clone();
        async move {
            let command = store.get_command(&id).await.unwrap().unwrap();
            let dispatch = command.work.dispatch.unwrap();
            let current = store
                .get_agent(&dispatch.claim.agent_id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                current.conversation.operation.unwrap().sequence,
                dispatch.operation_sequence
            );
            assert_eq!(command.status, AgentResponseStatus::InProgress);
            assert!(store.agent_log(&current.id, 0, 20).await.unwrap().iter().any(|entry| matches!(&entry.kind, AgentLogKind::TurnStarted { origin_key: Some(key), .. } if key == &format!("command:{}", id.as_str()))));
            Ok(())
        }
    });
    let service = AgentOperationService::new(
        store.clone(),
        TestRuntimeRegistry::new(full_capabilities(), sender),
    );
    let caller = owner();
    let (first, duplicate) = tokio::join!(
        service.execute_claimed_command(&caller, &claimed),
        service.execute_claimed_command(&caller, &claimed)
    );
    assert_ne!(first.is_ok(), duplicate.is_ok());
    assert_eq!(sends.load(std::sync::atomic::Ordering::SeqCst), 1);
    let stored = store
        .get_command(&admitted.receipt.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.receipt, admitted.receipt);
    assert!(stored.work.dispatch.is_some());
    let claim = &claimed.work.lease.as_ref().unwrap().claim;
    assert_eq!(
        store
            .reject_command(
                claim,
                CommandFailureCode::RuntimeUnavailable,
                crate::now_rfc3339()
            )
            .await,
        Err(CommandLedgerError::Conflict)
    );
    store
        .release_command_claim(claim, crate::now_rfc3339())
        .await
        .unwrap();
    assert!(store
        .claim_next_command(request(&agent, "replacement", &crate::now_rfc3339()))
        .await
        .unwrap()
        .is_none());
    assert!(service
        .execute_claimed_command(&owner(), &claimed)
        .await
        .is_err());
    assert_eq!(
        store
            .agent_log(&agent.id, 0, 50)
            .await
            .unwrap()
            .iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::OwnerMessage { .. }))
            .count(),
        1
    );
}

#[tokio::test]
async fn substituted_input_or_metadata_rolls_back_both_agent_and_ledger() {
    for metadata_only in [false, true] {
        let (store, agent, parent) = fixture(AgentStatus::Ready).await;
        admit(
            &store,
            &agent,
            &parent,
            "one",
            AgentCommand::message("original"),
        )
        .await;
        let claimed = store
            .claim_next_command(request(&agent, "a", &crate::now_rfc3339()))
            .await
            .unwrap()
            .unwrap();
        let mut changed = claimed.clone();
        if let AgentCommand::Message {
            input, metadata, ..
        } = &mut changed.receipt.envelope.command
        {
            if metadata_only {
                metadata.insert("extra".into(), "different".into());
            } else {
                *input = AgentInput::text("substituted");
            }
        }
        changed.receipt.envelope.request_fingerprint =
            changed.receipt.envelope.command.fingerprint().unwrap();
        let (sender, inputs) = recording_sender(Ok(()));
        let service = AgentOperationService::new(
            store.clone(),
            TestRuntimeRegistry::new(full_capabilities(), sender),
        );
        assert_eq!(
            service
                .execute_claimed_command(&owner(), &changed)
                .await
                .unwrap_err(),
            AgentOperationError::Conflict
        );
        assert!(inputs.lock().unwrap().is_empty());
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap(),
            Some(agent.clone())
        );
        assert_eq!(
            store
                .get_command(&claimed.receipt.envelope.command_id)
                .await
                .unwrap(),
            Some(claimed)
        );
        assert!(store.agent_log(&agent.id, 0, 20).await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn changed_task_alone_refuses_the_guarded_dispatch_without_any_write() {
    use crate::ids::AgentCommandId;
    use crate::sandbox::answer_deliverables::DeliverableResource;
    use crate::sandbox::store::{
        AgentConversationMutation, AgentConversationStore, SandboxMutationGuard, SandboxStoreError,
    };
    use crate::sandbox::task_acceptance::{
        TaskAcceptance, TaskAcceptanceAction, TaskAcceptanceIntent, TaskRequirement,
        TaskRequirementEvidence,
    };

    let (store, agent, parent) = fixture(AgentStatus::Ready).await;
    let intent = TaskAcceptanceIntent {
        version: 1,
        action: TaskAcceptanceAction::Declare {
            requirements: vec![TaskRequirement {
                id: "report".into(),
                required: true,
                evidence: TaskRequirementEvidence::Deliverable {
                    resource: DeliverableResource::LiveFile { path: "out/report.csv".into() },
                },
            }],
        },
    };
    let mut command = AgentCommand::message("Prepare the report");
    let AgentCommand::Message { input, .. } = &mut command else {
        unreachable!();
    };
    input.task_acceptance = Some(intent.clone());
    admit(&store, &agent, &parent, "task", command).await;
    let at = crate::now_rfc3339();
    let claimed = store
        .claim_next_command(request(&agent, "worker", &at))
        .await
        .unwrap()
        .unwrap();
    let claim = &claimed.work.lease.as_ref().unwrap().claim;
    let generation = agent.conversation.runtime_generation.unwrap();
    let sequence = agent.conversation.last_seq + 1;
    let turn = sequence + 1;
    let mut next = agent.clone();
    next.conversation.operation = Some(AgentOperationRecord::new(
        sequence,
        generation,
        turn,
        AgentOperationIntent::send_message("Prepare the report"),
        at.clone(),
    ).unwrap());
    next.conversation.active_turn = Some(turn);
    next.conversation.observations.task_acceptance =
        Some(TaskAcceptance::bind(None, &intent, &claim.command_id, turn).unwrap());
    next.transition(AgentStatus::Working, at.clone(), None).unwrap();
    let logs = vec![
        AgentLogKind::OperationDeliveryChanged {
            operation_sequence: sequence,
            operation: AgentOperationKind::SendMessage,
            state: AgentOperationDelivery::DispatchFenced,
        },
        AgentLogKind::TurnStarted {
            model: Some(agent.settings().model),
            turn_sequence: turn,
            origin_key: Some(format!("command:{}", claim.command_id.as_str())),
        },
        AgentLogKind::OwnerMessage { content: "Prepare the report".into() },
        AgentLogKind::StatusChanged { from: AgentStatus::Ready, to: AgentStatus::Working },
    ];
    next.conversation.last_seq += logs.len() as u64;
    let exact = AgentConversationMutation {
        settings_fence: None,
        command_claim: Some(claim.clone()),
        execution_fence: None,
        trigger_execution_fence: None,
        admission_guard: Some(SandboxMutationGuard::capture(&parent)),
        expected_agent_revision: agent.revision,
        expected_last_seq: agent.conversation.last_seq,
        runtime_generation: generation,
        agent: next,
        appended_at: at,
        agent_logs: logs,
    };
    let mut changed = exact.clone();
    changed.agent.conversation.observations.task_acceptance.as_mut().unwrap().task_id =
        AgentCommandId::generate();
    changed.agent.validate_conversation().unwrap();
    assert_eq!(store.commit_agent_conversation(changed).await, Err(SandboxStoreError::Conflict));
    assert_eq!(store.get_agent(&agent.id).await.unwrap().as_ref(), Some(&agent));
    assert_eq!(store.get_command(&claim.command_id).await.unwrap().as_ref(), Some(&claimed));
    assert!(store.agent_log(&agent.id, 0, 20).await.unwrap().is_empty());

    let appended = store.commit_agent_conversation(exact.clone()).await.unwrap();
    assert_eq!(appended.len(), exact.agent_logs.len());
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(exact.agent));
    let stored = store.get_command(&claim.command_id).await.unwrap().unwrap();
    assert_eq!(stored.receipt, claimed.receipt);
    assert!(stored.work.dispatch.is_some());
}

#[tokio::test]
async fn changed_turn_rejects_a_claimed_control_without_touching_the_new_turn() {
    let (store, agent, parent) = fixture(AgentStatus::Working).await;
    admit(&store, &agent, &parent, "one", AgentCommand::Interrupt).await;
    let claimed = store
        .claim_next_command(request(&agent, "a", &crate::now_rfc3339()))
        .await
        .unwrap()
        .unwrap();
    let mut next = agent.clone();
    next.conversation.active_turn = Some(ACTIVE_TURN + 1);
    next.revision += 1;
    store
        .save_agent(agent.revision, next.clone())
        .await
        .unwrap();
    let (sender, inputs) = recording_sender(Ok(()));
    let service = AgentOperationService::new(
        store.clone(),
        TestRuntimeRegistry::new(full_capabilities(), sender),
    );
    assert_eq!(
        service
            .execute_claimed_command(&owner(), &claimed)
            .await
            .unwrap_err(),
        AgentOperationError::Conflict
    );
    assert!(inputs.lock().unwrap().is_empty());
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(next));
}

#[tokio::test]
async fn claimed_input_forwards_the_edited_message_and_refuses_retained_dispatch() {
    use layer3_adapter::ConversationInput;

    let (store, agent, parent) = fixture(AgentStatus::Ready).await;
    let original = admit(&store, &agent, &parent, "edited-claim", AgentCommand::message("original")).await;
    let mut edit = reservation(&agent, &parent, "edit-request");
    edit.envelope.command = AgentCommand::Interrupt;
    edit.envelope.request_fingerprint = edit.envelope.command.fingerprint().unwrap();
    edit.response_id = None;
    edit.admitted_at = original.receipt.admitted_at.clone();
    edit.queue_deadline = original.queue_deadline.clone();
    let outcome = store.edit_queued_input(QueuedInputReservation {
        cancellation: QueuedCancellationReservation {
            command: edit,
            observed_agent: agent.clone().into(),
            target: QueuedCancellationTarget {
                response_id: original.receipt.response_id.clone().unwrap(),
                source_command_id: original.receipt.envelope.command_id.clone(),
                expected_command_revision: original.revision,
            },
        },
        text: "edited payload".into(),
    }).await.unwrap();
    assert!(matches!(outcome, QueuedInputOutcome::Applied(_)));
    let now = crate::now_rfc3339();
    let live = store.claim_next_command(request(&agent, "worker", &now)).await.unwrap().unwrap();
    assert_eq!(live.receipt, original.receipt);
    let (sender, inputs) = recording_sender(Ok(()));
    let registry = TestRuntimeRegistry::new(full_capabilities(), sender);
    let service = AgentOperationService::new(store.clone(), registry.clone());

    let mut bound = live.clone();
    bound.status = AgentResponseStatus::InProgress;
    bound.work.dispatch = Some(CommandDispatch {
        claim: live.work.lease.as_ref().unwrap().claim.clone(),
        operation_sequence: 1,
        turn_sequence: 2,
        runtime_generation: 3,
        fenced_at: now,
        delivery: AgentOperationDelivery::DispatchFenced,
    });
    bound.validate().unwrap();
    assert_eq!(
        service.execute_claimed_command(&owner(), &bound).await,
        Err(AgentOperationError::Conflict),
    );
    assert_eq!(registry.resolutions(), 0);
    assert!(inputs.lock().unwrap().is_empty());

    service.execute_claimed_command(&owner(), &live).await.unwrap();
    assert!(matches!(inputs.lock().unwrap().as_slice(),
        [ConversationInput::RecoverablePrompt {content, ..}] if prompt_text(content) == "edited payload"));
    let stored = store.get_command(&original.receipt.envelope.command_id).await.unwrap().unwrap();
    assert_eq!(stored.receipt, original.receipt);
    assert_eq!(stored.work.dispatch.unwrap().claim, live.work.lease.unwrap().claim);
}

#[tokio::test]
async fn expired_or_replaced_claim_never_reaches_runtime() {
    let (store, agent, parent) = fixture(AgentStatus::Ready).await;
    admit(&store, &agent, &parent, "one", AgentCommand::message("one")).await;
    let past = crate::rfc3339_at(SystemTime::now() - Duration::from_secs(60));
    let old = store
        .claim_next_command(request(&agent, "a", &past))
        .await
        .unwrap()
        .unwrap();
    let (sender, inputs) = recording_sender(Ok(()));
    let service = AgentOperationService::new(
        store.clone(),
        TestRuntimeRegistry::new(full_capabilities(), sender),
    );
    assert_eq!(
        service
            .execute_claimed_command(&owner(), &old)
            .await
            .unwrap_err(),
        AgentOperationError::Conflict
    );
    let live = store
        .claim_next_command(request(&agent, "b", &crate::now_rfc3339()))
        .await
        .unwrap()
        .unwrap();
    store
        .release_command_claim(
            &live.work.lease.as_ref().unwrap().claim,
            crate::now_rfc3339(),
        )
        .await
        .unwrap();
    store
        .claim_next_command(request(&agent, "c", &crate::now_rfc3339()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        service
            .execute_claimed_command(&owner(), &live)
            .await
            .unwrap_err(),
        AgentOperationError::Conflict
    );
    assert!(inputs.lock().unwrap().is_empty());
}

#[tokio::test]
async fn memory_personal_dispatch_checks_the_policy_incarnation_before_writing() {
    use crate::resource_access::{
        OrganizationOwnershipEvidence, ResourceActor, ResourceOwner, ResourcePolicyRecord,
    };
    use crate::sandbox::store::PageRequest;

    for case in ["valid", "corrupt", "wrong_birth", "wrong_owner", "organization"] {
        let (store, agent, parent) = fixture(AgentStatus::Ready).await;
        admit(&store, &agent, &parent, "policy", AgentCommand::message("one")).await;
        let claimed = store
            .claim_next_command(request(&agent, "worker", &crate::now_rfc3339()))
            .await
            .unwrap()
            .unwrap();
        let mut policy = ResourcePolicyRecord {
            sandbox_id: parent.id.clone(),
            sandbox_created_at: parent.created_at.clone(),
            owner: ResourceOwner::Person { subject: parent.owner.clone() },
            revision: 1,
            organization_evidence: None,
        };
        match case {
            "corrupt" => policy.revision = 0,
            "wrong_birth" => policy.sandbox_created_at = "2025-01-01T00:00:00Z".into(),
            "wrong_owner" => policy.owner = ResourceOwner::Person { subject: crate::SubjectId::new("other") },
            "organization" => {
                policy.owner = ResourceOwner::Organization { subject: parent.owner.clone() };
                policy.organization_evidence = Some(OrganizationOwnershipEvidence {
                    issuer: "https://identity.test".into(),
                    organization: parent.owner.clone(),
                    admitted_by: ResourceActor::Human { subject: crate::SubjectId::new("admin") },
                    verified_at: NOW.into(),
                });
            }
            _ => {}
        }
        let expected = policy.personal_owner_of(&parent);
        store.set_resource_policy_for_test(policy);
        let id = &claimed.receipt.envelope.command_id;
        let page = PageRequest::new(20, None).unwrap();
        let audits = store.command_authorization_audits(id, &page).await.unwrap().items;
        let (sender, inputs) = recording_sender(Ok(()));
        let service = AgentOperationService::new(
            store.clone(),
            TestRuntimeRegistry::new(full_capabilities(), sender),
        );
        let result = service.execute_claimed_command(&owner(), &claimed).await;
        if case == "valid" {
            assert_eq!(expected, Ok(true));
            result.unwrap();
            assert_eq!(inputs.lock().unwrap().len(), 1);
        } else {
            if case == "organization" {
                assert_eq!(expected, Ok(false));
                assert_eq!(result, Err(AgentOperationError::Conflict));
            } else {
                assert!(expected.is_err());
                assert!(matches!(result, Err(AgentOperationError::Corrupt(_))));
            }
            assert!(inputs.lock().unwrap().is_empty());
            assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
            assert_eq!(store.get_command(id).await.unwrap().as_ref(), Some(&claimed));
            assert!(store.agent_log(&claimed.receipt.envelope.agent_id, 0, 20).await.unwrap().is_empty());
        }
        assert_eq!(store.command_authorization_audits(id, &page).await.unwrap().items, audits);
    }
}

#[tokio::test]
async fn claimed_answer_context_requires_the_original_decimal_and_explicit_turn() {
    let (store, agent, parent) = fixture(AgentStatus::Ready).await;
    admit(&store, &agent, &parent, "answer-context", AgentCommand::message("input")).await;
    let command = store
        .claim_next_command(request(&agent, "worker", &crate::now_rfc3339()))
        .await
        .unwrap()
        .unwrap();
    let stored = |order, answer: &str| AgentCommand::Message {
        input: AgentInput::text("input"),
        order,
        metadata: std::collections::BTreeMap::from([("cma.answer_sequence".into(), answer.into())]),
    };
    let explicit = AgentInputOrder::AfterTurn { turn_sequence: Some(4) };
    let exact = stored(explicit, "7");
    let mut observed = command.clone();
    observed.receipt.envelope.request_fingerprint = exact.fingerprint().unwrap();
    observed.receipt.envelope.command = exact;
    observed.validate().unwrap();

    for (order, answer) in [
        (AgentInputOrder::Append, "7"),
        (AgentInputOrder::AfterLatestTurn { turn_sequence: 4 }, "7"),
        (AgentInputOrder::AfterTurn { turn_sequence: None }, "7"),
        (explicit, "07"),
        (explicit, "+7"),
        (explicit, "7 "),
        (explicit, "18446744073709551616"),
        (explicit, "4"),
    ] {
        let mut invalid = command.clone();
        invalid.receipt.envelope.command = stored(order, answer);
        assert_eq!(invalid.receipt.envelope.command.canonical(),
            Err(AgentOperationError::InvalidRequest("answer context is invalid".into())));
        assert_eq!(invalid.validate(), Err(CommandLedgerError::Corrupt));
    }
}

#[tokio::test]
async fn claimed_message_integrity_keeps_canonical_metadata_precedence_and_original_predecessor() {
    let (store, agent, parent) = fixture(AgentStatus::Ready).await;
    admit(&store, &agent, &parent, "canonical", AgentCommand::message("input")).await;
    let command = store
        .claim_next_command(request(&agent, "worker", &crate::now_rfc3339()))
        .await
        .unwrap()
        .unwrap();
    command.validate().unwrap();

    let metadata = std::collections::BTreeMap::from([("λ".repeat(64), "β".repeat(512))]);
    let stored = |order| AgentCommand::Message {
        input: AgentInput::text("input"),
        order,
        metadata: metadata.clone(),
    };
    let mut edited = command.clone();
    let original = stored(AgentInputOrder::AfterTurn { turn_sequence: Some(u64::MAX) });
    edited.receipt.envelope.request_fingerprint = original.fingerprint().unwrap();
    edited.receipt.envelope.command = original.clone();
    assert_eq!(original.canonical().unwrap(), original);
    edited.validate().unwrap();

    for (order, diagnostic) in [
        (AgentInputOrder::AfterLatestTurn { turn_sequence: u64::MAX }, "previous turn sequence is invalid"),
        (AgentInputOrder::InterruptAfterTurn { turn_sequence: 0 }, "interrupted turn sequence is invalid"),
    ] {
        edited.receipt.envelope.command = stored(order);
        assert_eq!(edited.receipt.envelope.command.canonical(),
            Err(AgentOperationError::InvalidRequest(diagnostic.into())));
        if let AgentCommand::Message { metadata, .. } = &mut edited.receipt.envelope.command {
            metadata.insert("second".into(), "β".repeat(513));
        }
        assert_eq!(edited.receipt.envelope.command.canonical(),
            Err(AgentOperationError::InvalidRequest("turn metadata is invalid".into())));
        assert_eq!(edited.validate(), Err(CommandLedgerError::Corrupt));
    }
}

#[tokio::test]
async fn retained_command_checks_header_and_receipt_before_the_claimed_dispatch() {
    let (store, agent, parent) = fixture(AgentStatus::Ready).await;
    admit(&store, &agent, &parent, "retained", AgentCommand::message("one")).await;
    let command = store
        .claim_next_command(request(&agent, "worker", &crate::now_rfc3339()))
        .await
        .unwrap()
        .unwrap();
    command.validate().unwrap();
    let mutations: [fn(&mut AdmittedAgentCommand); 9] = [
        |row| row.receipt.envelope.schema_version += 1,
        |row| row.receipt.envelope.correlation_id = " ".into(),
        |row| row.receipt.envelope.authorization.grant_revision = Some(0),
        |row| row.receipt.envelope.request_fingerprint.push('x'),
        |row| row.receipt.agent_order = 0,
        |row| row.receipt.response_id = None,
        |row| row.queue_deadline = row.receipt.admitted_at.clone(),
        |row| row.key_sha256 = "A".repeat(64),
        |row| row.revision = 0,
    ];
    for change in mutations {
        let mut changed = command.clone();
        change(&mut changed);
        assert_eq!(changed.validate(), Err(CommandLedgerError::Corrupt));
    }
}

#[tokio::test]
async fn retained_work_validates_the_original_cursor_lease_and_dispatch() {
    let (store, agent, parent) = fixture(AgentStatus::Ready).await;
    admit(&store, &agent, &parent, "retained", AgentCommand::message("one")).await;
    let at = crate::now_rfc3339();
    let mut command = store
        .claim_next_command(request(&agent, "worker", &at))
        .await
        .unwrap()
        .unwrap();
    command.status = AgentResponseStatus::InProgress;
    command.work.dispatch = Some(CommandDispatch {
        claim: command.work.lease.as_ref().unwrap().claim.clone(),
        operation_sequence: 3,
        turn_sequence: 4,
        runtime_generation: 1,
        fenced_at: at,
        delivery: AgentOperationDelivery::DispatchFenced,
    });
    command.work.observation = Some(CommandObservation {
        event_cursor: 3,
        delivery: AgentOperationDelivery::DispatchFenced,
    });
    command.validate().unwrap();
    let mutations: [fn(&mut AdmittedAgentCommand); 13] = [
        |row| row.work.observation.as_mut().unwrap().event_cursor = 2,
        |row| row.work.dispatch = None,
        |row| row.status = AgentResponseStatus::Queued,
        |row| row.status = AgentResponseStatus::Completed,
        |row| row.work.lease.as_mut().unwrap().claim.holder = " ".into(),
        |row| row.work.lease.as_mut().unwrap().expires_at = "invalid".into(),
        |row| row.work.lease.as_mut().unwrap().claim.agent_id = crate::AgentId::generate(),
        |row| row.work.lease.as_mut().unwrap().claim.command_id = crate::ids::AgentCommandId::generate(),
        |row| row.work.dispatch.as_mut().unwrap().claim.agent_id = crate::AgentId::generate(),
        |row| row.work.dispatch.as_mut().unwrap().claim.command_id = crate::ids::AgentCommandId::generate(),
        |row| row.work.dispatch.as_mut().unwrap().runtime_generation = 0,
        |row| row.work.failure = Some(CommandFailure {
            code: CommandFailureCode::RuntimeLost,
            at: "invalid".into(),
        }),
        |row| row.work.dispatch.as_mut().unwrap().fenced_at = "invalid".into(),
    ];
    for change in mutations {
        let mut other = command.clone();
        change(&mut other);
        assert_eq!(other.validate(), Err(CommandLedgerError::Corrupt));
    }
}

#[tokio::test]
async fn personal_claim_checks_ledger_then_actor_before_the_lease() {
    let (store, agent, parent) = fixture(AgentStatus::Ready).await;
    let command = admit(&store, &agent, &parent, "actor", AgentCommand::message("one")).await;
    let (sender, inputs) = recording_sender(Ok(()));
    let service = AgentOperationService::new(
        store,
        TestRuntimeRegistry::new(full_capabilities(), sender),
    );
    let caller = owner();
    let mut foreign = command.clone();
    foreign.receipt.envelope.actor = AgentActor::Human { subject: crate::SubjectId::new("foreign") };
    let mut delegated = command.clone();
    delegated.receipt.envelope.actor = AgentActor::Api {
        subject: caller.subject.clone(),
        delegation_id: Some("external".into()),
    };
    for invalid_actor in [foreign, delegated] {
        invalid_actor.validate().unwrap();
        assert!(invalid_actor.work.lease.is_none());
        let mut malformed = invalid_actor.clone();
        malformed.revision = 0;
        assert_eq!(
            service.execute_claimed_command(&caller, &malformed).await.unwrap_err(),
            AgentOperationError::Corrupt("command ledger is invalid".into())
        );
        assert_eq!(
            service.execute_claimed_command(&caller, &invalid_actor).await.unwrap_err(),
            AgentOperationError::Forbidden
        );
    }
    assert_eq!(
        service.execute_claimed_command(&caller, &command).await.unwrap_err(),
        AgentOperationError::Conflict
    );
    assert!(inputs.lock().unwrap().is_empty());
}

#[tokio::test]
async fn channel_attribution_cannot_impersonate_a_personal_caller() {
    let (store, agent, parent) = fixture(AgentStatus::Ready).await;
    let mut reservation = reservation(&agent, &parent, "channel");
    reservation.admitted_at = crate::now_rfc3339();
    reservation.queue_deadline = after(&reservation.admitted_at, 300);
    reservation.envelope.actor = AgentActor::Channel {
        bridge_id: "bridge".into(),
        grant_id: "grant".into(),
        platform: "fixture".into(),
        chat_id: "chat".into(),
        sender_id: "sender".into(),
    };
    let retained = reservation.record(1, 0, None).unwrap();
    assert_eq!(
        store.reserve_command(reservation).await,
        Err(CommandLedgerError::Invalid)
    );
    assert!(store
        .claim_next_command(request(&agent, "a", &crate::now_rfc3339()))
        .await
        .unwrap()
        .is_none());
    let (sender, inputs) = recording_sender(Ok(()));
    let service =
        AgentOperationService::new(store, TestRuntimeRegistry::new(full_capabilities(), sender));
    assert_eq!(
        service
            .execute_claimed_command(&owner(), &retained)
            .await
            .unwrap_err(),
        AgentOperationError::Forbidden
    );
    assert!(inputs.lock().unwrap().is_empty());
}
