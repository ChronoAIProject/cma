use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::agent_operation_test_support::{retained_launch_home, sandbox as lifecycle_sandbox};
use layer2_core::sandbox::store::{validate_agent_conversation_admission, AgentConversationMutation};
use layer2_core::sandbox::{SandboxRuntimeUpdateRequest, SandboxRuntimeUpdateState};

async fn publishing_parent(store: &InMemorySandboxStore, agent: &Agent, rotation: bool) -> Sandbox {
    let mut parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let revision = parent.revision;
    let stamp = layer2_core::now_rfc3339();
    let generation = agent.conversation.runtime_generation.unwrap();
    let mut runtime = lifecycle_sandbox().runtime.unwrap();
    runtime.provision_generation = Some(generation);
    parent.lifecycle.home = Some(Box::new(retained_launch_home(&parent.id)));
    parent.lifecycle.runtime_generation_high_water = generation - 1;
    parent.lifecycle.home_recovery = parent.lifecycle.select_home_recovery_for_test().unwrap();
    parent.lifecycle.runtime_generation_high_water = generation;
    let (status, kind) = if rotation {
        let target = "image-v2".to_owned();
        parent.lifecycle.rollback_image = Some(runtime.runtime_version.clone());
        runtime.runtime_version = target.clone();
        parent.lifecycle.runtime_update = Some(SandboxRuntimeUpdateState {
            checked_at: stamp.clone(),
            observed_version: target.clone(),
            request: Some(SandboxRuntimeUpdateRequest {
                target_version: target,
                requested_at: stamp.clone(),
                automatic: false,
                started_at: Some(stamp.clone()),
                completed_at: None,
                failed_at: None,
                failure: None,
                retained_transition: None,
            }),
        });
        (SandboxStatus::Rotating, MajorOpKind::UpdateSandboxImage)
    } else {
        (SandboxStatus::Reviving, MajorOpKind::ReviveSandbox)
    };
    let now_ms = i64::try_from(layer2_core::seconds_from_rfc3339(&stamp).unwrap()).unwrap() * 1_000;
    let lease = ActiveOpLease::successor(
        None,
        "prepared-parent".into(),
        kind,
        "lifecycle-worker".into(),
        now_ms,
    )
    .unwrap();
    parent.runtime = Some(runtime);
    parent.transition(status, stamp, None).unwrap();
    parent.hydrate_operation_lease(Some(lease));
    parent.validate().unwrap();
    store.save_sandbox(revision, parent.clone()).await.unwrap();
    parent
}

#[tokio::test]
async fn claimed_message_waits_for_published_active_before_fencing_or_starting_a_turn() {
    for rotation in [false, true] {
        let (store, access, _, agent) = execution_fixture(MAX_MEMBERSHIP_AGE).await;
        grant(&store, ShareMode::OrgRoles).await;
        let command = claim(&store, &agent, "admin").await;
        let mut parent = publishing_parent(&store, &agent, rotation).await;
        let history = store.agent_log(&agent.id, 0, 100).await.unwrap();
        let authorization = access
            .authorize_command_execution(
                &context("admin"),
                "selected-credential",
                &command.receipt.envelope,
            )
            .await
            .unwrap();
        let (runtime, sends) = runtime(store.clone(), None, 0);
        let operations = AgentOperationService::new(store.clone(), runtime);
        assert!(matches!(
            operations
                .execute_resource_claim(&authorization, &command)
                .await,
            Err(AgentOperationError::StatusConflict { .. })
        ));
        assert_eq!(sends.load(Ordering::SeqCst), 0);
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap(),
            Some(agent.clone())
        );
        assert_eq!(
            store
                .get_command(&command.receipt.envelope.command_id)
                .await
                .unwrap(),
            Some(command.clone())
        );
        assert_eq!(store.agent_log(&agent.id, 0, 100).await.unwrap(), history);

        let revision = parent.revision;
        let operation = parent.operation_lease().unwrap();
        assert_eq!(operation.op_fence, 1);
        let published_at = layer2_core::now_rfc3339();
        if let Some(update) = &mut parent.lifecycle.runtime_update {
            update.request.as_mut().unwrap().completed_at = Some(published_at.clone());
            parent.lifecycle.rollback_image = None;
        }
        parent.lifecycle.cancel_operation_for_test();
        parent
            .transition(SandboxStatus::Active, published_at, None)
            .unwrap();
        parent.validate().unwrap();
        store.save_sandbox(revision, parent).await.unwrap();
        operations
            .execute_resource_claim(&authorization, &command)
            .await
            .unwrap();
        let retained = store
            .get_command(&command.receipt.envelope.command_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(retained.receipt, command.receipt);
        assert!(retained.work.dispatch.is_some());
        assert_eq!(sends.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn transaction_refuses_claimed_input_before_active_publication() {
    for rotation in [false, true] {
        let (store, _, _, agent) = execution_fixture(MAX_MEMBERSHIP_AGE).await;
        let command = claim(&store, &agent, "owner").await;
        let parent = publishing_parent(&store, &agent, rotation).await;
        let mutation = AgentConversationMutation {
            settings_fence: None,
            command_claim: Some(command.work.lease.unwrap().claim),
            execution_fence: None,
            trigger_execution_fence: None,
            admission_guard: Some(SandboxMutationGuard::capture(&parent)),
            expected_agent_revision: agent.revision,
            expected_last_seq: agent.conversation.last_seq,
            runtime_generation: agent.conversation.runtime_generation.unwrap(),
            agent: agent.clone(),
            appended_at: layer2_core::now_rfc3339(),
            agent_logs: vec![AgentLogKind::OwnerMessage {
                content: "retained input".into(),
            }],
        };
        assert_eq!(
            validate_agent_conversation_admission(&agent, Some(&parent), &mutation),
            Err(layer2_core::sandbox::store::SandboxStoreError::Conflict)
        );
    }
}

#[tokio::test]
async fn followup_is_dispatched_once_after_a_long_turn() {
    verify_followup_dispatch(780).await;
}

#[tokio::test]
async fn followup_is_dispatched_once_after_the_ordinary_deadline() {
    verify_followup_dispatch(301).await;
}

async fn verify_followup_dispatch(elapsed: u64) {
    let (store, access, authority, mut agent) = execution_fixture(MAX_MEMBERSHIP_AGE).await;
    let revision = agent.revision;
    agent.status = AgentStatus::Working;
    agent.conversation.active_turn = Some(1);
    agent.revision += 1;
    store.save_agent(revision, agent.clone()).await.unwrap();
    let access = Arc::new(access);
    let service = AgentCommandService::new(store.clone(), access.clone(), authority);
    let owner = context("owner");
    let request = submission("long-turn-followup");
    let submit_command = || {
        service.admit(
            &owner,
            "selected-credential",
            CommandSubmissionSource::Api,
            request.clone(),
        )
    };
    let accepted = submit_command().await.unwrap();
    let id = &accepted.receipt.command_id;
    let original = store.get_command(id).await.unwrap().unwrap();
    let start = layer2_core::seconds_from_rfc3339(&original.receipt.admitted_at).unwrap();
    let at =
        |elapsed| layer2_core::rfc3339_at(SystemTime::UNIX_EPOCH + Duration::from_secs(start + elapsed));
    assert_eq!(original.status, AgentResponseStatus::Queued);
    assert!(!command_ready_for_claim(&original, Some(&agent), &at(300)));

    let changed = service
        .edit_queued_input(
            &owner,
            "selected-credential",
            CommandSubmissionSource::Api,
            QueuedInputSubmission {
                agent_id: agent.id.clone(),
                target: QueuedCancellationTarget {
                    response_id: accepted.receipt.response_id.clone().unwrap(),
                    source_command_id: id.clone(),
                    expected_command_revision: original.revision,
                },
                idempotency_key: "edit-followup".into(),
                text: "revised follow-up".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(changed.binding.text, "revised follow-up");
    let edited = store.get_command(id).await.unwrap().unwrap();
    assert_eq!(edited.queue_deadline, original.queue_deadline);

    let revision = agent.revision;
    agent.status = AgentStatus::Ready;
    agent.conversation.active_turn = None;
    agent.revision += 1;
    store.save_agent(revision, agent.clone()).await.unwrap();
    let repeated = submit_command().await.unwrap();
    assert_eq!(repeated.receipt, accepted.receipt);
    assert_eq!(repeated.queue_deadline, original.queue_deadline);
    let claimed = store
        .claim_next_command(CommandClaimRequest {
            agent_id: agent.id.clone(),
            holder: "successor".into(),
            now: at(elapsed),
            expires_at: at(elapsed + 30),
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&claimed.receipt.envelope.command_id, id);
    assert_eq!(claimed.queue_deadline, original.queue_deadline);
    assert!(!claimed.queue_expired(&at(elapsed)));
    let authorization = access
        .authorize_command_execution(&owner, "selected-credential", &claimed.receipt.envelope)
        .await
        .unwrap();
    let (runtime, sends) = runtime(store.clone(), None, 0);
    let operations = AgentOperationService::new(store.clone(), runtime);
    operations
        .execute_resource_claim(&authorization, &claimed)
        .await
        .unwrap();
    assert!(operations
        .execute_resource_claim(&authorization, &claimed)
        .await
        .is_err());
    assert_eq!(sends.load(Ordering::SeqCst), 1);
}
