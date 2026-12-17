use super::*;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use crate::sandbox::lifecycle_test_support::{retained_launch_home, sandbox as lifecycle_sandbox};
use crate::sandbox::store::{validate_agent_conversation_admission, AgentConversationMutation};
use crate::sandbox::{SandboxRuntimeUpdateRequest, SandboxRuntimeUpdateState};

async fn publishing_parent(store: &InMemorySandboxStore, agent: &Agent, rotation: bool) -> Sandbox {
    let mut parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let revision = parent.revision;
    let stamp = crate::now_rfc3339();
    let generation = agent.conversation.runtime_generation.unwrap();
    let mut runtime = lifecycle_sandbox().runtime.unwrap();
    runtime.provision_generation = Some(generation);
    parent.lifecycle.home = Some(Box::new(retained_launch_home(&parent.id)));
    parent.lifecycle.runtime_generation_high_water = generation - 1;
    parent.lifecycle.home_recovery = parent.lifecycle.select_home_recovery().unwrap();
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
    let now_ms = i64::try_from(crate::seconds_from_rfc3339(&stamp).unwrap()).unwrap() * 1_000;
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
        let published_at = crate::now_rfc3339();
        if let Some(update) = &mut parent.lifecycle.runtime_update {
            update.request.as_mut().unwrap().completed_at = Some(published_at.clone());
            parent.lifecycle.rollback_image = None;
        }
        parent.lifecycle.cancel_operation();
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
            appended_at: crate::now_rfc3339(),
            agent_logs: vec![AgentLogKind::OwnerMessage {
                content: "retained input".into(),
            }],
        };
        assert_eq!(
            validate_agent_conversation_admission(&agent, Some(&parent), &mutation),
            Err(crate::sandbox::store::SandboxStoreError::Conflict)
        );
    }
}
