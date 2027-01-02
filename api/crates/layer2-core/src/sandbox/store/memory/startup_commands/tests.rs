use super::*;

#[tokio::test]
async fn startup_admission_replays_the_pending_command_and_releases_it_on_ready() {
    assert_startup_command(None).await;
}

#[tokio::test]
async fn onboarding_execution_proof_retains_setup_and_task_purpose() {
    use crate::sandbox::FirstMessagePurpose;
    for purpose in [FirstMessagePurpose::Setup, FirstMessagePurpose::Task] {
        assert_startup_command(Some(purpose)).await;
    }
}

async fn assert_startup_command(onboarding: Option<crate::sandbox::FirstMessagePurpose>) {
    use crate::sandbox::agent_io::{
        AgentCommandStore, AgentCommandWorkerStore, CommandClaimRequest,
    };
    use crate::sandbox::store::{AgentStartupPublication, AgentWorkerStore};
    use crate::sandbox::{FirstMessagePurpose, FirstMessageRecord};
    use std::time::{Duration, SystemTime};

    let store = super::super::agent_admission_tests::ready_store(2).await;
    bind_fixture_runtime(store.lock().sandboxes.values_mut().next().unwrap());
    let mut admission = super::super::agent_admission_tests::admission("memory-startup");
    admission.event_at = crate::rfc3339_at(SystemTime::now());
    if onboarding.is_some() {
        admission.origin = AgentOrigin::Lifecycle {
            operation_id: "fixture-onboarding".into(),
        };
        let digest = crate::profiles::content_digest(&admission.origin).unwrap();
        admission.creation_key = format!("lifecycle:{digest}");
        admission.created_by = Some(ResourceActor::Human {
            subject: admission.owner.clone(),
        });
    } else {
        admission.created_by = Some(ResourceActor::Api {
            subject: admission.owner.clone(),
            delegation_id: None,
        });
    }
    let mut prompt = FirstMessageRecord::new(
        admission.creation_key.clone(),
        "Prepare a release summary",
        admission.event_at.clone(),
    )
    .unwrap();
    prompt.purpose = onboarding.or(Some(FirstMessagePurpose::Task));
    admission.first_message = Some(prompt.clone());
    let created = store.admit_agent(admission.clone()).await.unwrap();
    let agent = &created.creation().agent;
    let tree = &created.creation().worktree;
    let first = store.lock().agent_startup[&agent.id]
        .first_command
        .clone()
        .unwrap();
    assert_eq!(first.input, prompt);
    let command = first.record;
    let mut changed = admission.clone();
    changed.first_message.as_mut().unwrap().purpose =
        Some(if prompt.purpose == Some(FirstMessagePurpose::Setup) {
            FirstMessagePurpose::Task
        } else {
            FirstMessagePurpose::Setup
        });
    assert!(matches!(
        store.admit_agent(changed).await,
        Err(SandboxStoreError::AgentCreationConflict)
    ));
    let replay = store.admit_agent(admission).await.unwrap();
    assert!(matches!(replay, AgentAdmissionResult::Existing(_)));
    assert_eq!(replay.creation(), created.creation());
    let now = SystemTime::now();
    let command_claim = CommandClaimRequest {
        agent_id: agent.id.clone(),
        holder: "command-worker".into(),
        now: crate::rfc3339_at(now),
        expires_at: crate::rfc3339_at(now + Duration::from_secs(5)),
    };
    let stored = store
        .get_command(&command.receipt.envelope.command_id)
        .await
        .unwrap();
    assert_eq!(stored.as_ref(), Some(&command));
    assert_eq!(
        store
            .get_admitted_command(&command.scope(), &command.key_sha256)
            .await
            .unwrap(),
        stored
    );
    if onboarding.is_some() {
        assert!(store.trigger_ready_for_claim(&command).await.is_err());
    }
    let pending = store
        .claim_next_command(command_claim.clone())
        .await
        .unwrap();
    assert!(pending.is_none());

    let (claim, proof) = claim_for_ready(&store, agent).await;
    assert_eq!(claim.lease.op_fence, 1);
    assert_eq!(claim.first_command, Some(command.receipt.clone()));
    let at = command_claim.now.clone();
    let state_before_fault = store.lock().clone();
    store
        .lock()
        .sandboxes
        .get_mut(&agent.sandbox_id)
        .unwrap()
        .runtime = None;
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Superseded
    );
    *store.lock() = state_before_fault.clone();
    store.lock().worktrees.get_mut(&tree.id).unwrap().revision += 1;
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Superseded
    );
    *store.lock() = state_before_fault.clone();
    store.lock().agent_logs.get_mut(&agent.id).unwrap().pop();
    assert!(matches!(
        store.publish_startup_ready(&claim, &proof, &at).await,
        Err(SandboxStoreError::SequenceConflict)
    ));
    *store.lock() = state_before_fault;

    let published = store
        .publish_startup_ready(&claim, &proof, &at)
        .await
        .unwrap();
    assert_eq!(published, AgentStartupPublication::Committed);
    if onboarding.is_some() {
        store.trigger_ready_for_claim(&command).await.unwrap();
        assert!(store.trigger_execution_proof(&command).await.is_err());
    }
    let advanced = store
        .claim_next_command(command_claim)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(advanced.receipt, command.receipt);
    if let Some(purpose) = onboarding {
        let authorization = store.trigger_execution_proof(&advanced).await.unwrap();
        assert_eq!(
            authorization.binding().is_onboarding_setup(),
            purpose == FirstMessagePurpose::Setup
        );
        assert_eq!(authorization.binding().receipt(), &command.receipt);
    }
    let replayed = store
        .publish_startup_ready(&claim, &proof, &at)
        .await
        .unwrap();
    assert_eq!(replayed, AgentStartupPublication::Replayed);
    let published_state = store.lock().clone();
    assert!(published_state.agent_startup[&agent.id].lease.is_none());
    store.lock().agent_startup.get_mut(&agent.id).unwrap().open = None;
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Unresolved
    );
    *store.lock() = published_state.clone();
    store
        .lock()
        .sandbox_events
        .get_mut(&agent.sandbox_id)
        .unwrap()
        .pop();
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Unresolved
    );
    for offset in 0..2 {
        *store.lock() = published_state.clone();
        {
            let mut state = store.lock();
            let logs = state.agent_logs.get_mut(&agent.id).unwrap();
            logs.remove(logs.len() - 1 - offset);
        }
        assert_eq!(
            store
                .publish_startup_ready(&claim, &proof, &at)
                .await
                .unwrap(),
            AgentStartupPublication::Unresolved
        );
    }
    *store.lock() = published_state.clone();
    store
        .lock()
        .agents
        .get_mut(&agent.id)
        .unwrap()
        .conversation
        .runtime_generation = Some(proof.runtime_generation + 1);
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Unresolved
    );
    *store.lock() = published_state.clone();
    store
        .lock()
        .worktrees
        .get_mut(&claim.worktree.id)
        .unwrap()
        .revision += 1;
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Unresolved
    );
    *store.lock() = published_state.clone();
    store
        .lock()
        .workspaces
        .get_mut(&claim.workspace.id)
        .unwrap()
        .created_at = "2020-01-01T00:00:00Z".to_owned();
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Unresolved
    );
    *store.lock() = published_state.clone();
    store
        .lock()
        .agent_commands
        .get_mut(&command.receipt.envelope.command_id)
        .unwrap()
        .receipt
        .event_cursor += 1;
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Unresolved
    );
    *store.lock() = published_state.clone();
    store
        .lock()
        .agent_startup
        .get_mut(&agent.id)
        .unwrap()
        .first_command
        .as_mut()
        .unwrap()
        .release_fence = None;
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Unresolved
    );
    *store.lock() = published_state;
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Replayed
    );
}

#[tokio::test]
async fn stop_cancels_the_original_command_before_startup_ready() {
    use crate::sandbox::agent_io::{
        AgentCommandStore, AgentCommandWorkerStore, AgentResponseStatus, CommandClaimRequest,
    };
    use crate::sandbox::store::{AgentStartupPublication, AgentStopRequest, AgentWorkerStore};
    use crate::sandbox::{AgentStopReason, FirstMessageRecord};
    let store = super::super::agent_admission_tests::ready_store(2).await;
    let mut admission = super::super::agent_admission_tests::admission("stop-before-ready");
    let now = std::time::SystemTime::now();
    let at = crate::rfc3339_at(now);
    admission.event_at.clone_from(&at);
    admission.origin = AgentOrigin::Trigger {
        trigger_id: "trg_fixture".into(),
        launch_id: "lch_fixture".into(),
    };
    admission.created_by = Some(ResourceActor::Trigger {
        subject: admission.owner.clone(),
        launch_id: crate::LaunchId("lch_fixture".into()),
    });

    admission.first_message = Some(
        FirstMessageRecord::new(
            admission.creation_key.clone(),
            "Retain the original command.",
            at.clone(),
        )
        .unwrap(),
    );
    bind_fixture_runtime(store.lock().sandboxes.values_mut().next().unwrap());
    let created = store.admit_agent(admission).await.unwrap();
    let agent = &created.creation().agent;
    let original = store.lock().agent_startup[&agent.id]
        .first_command
        .as_ref()
        .unwrap()
        .record
        .clone();
    let id = &original.receipt.envelope.command_id;
    assert_eq!(store.get_command(id).await.unwrap(), Some(original.clone()));
    let late_at = now + std::time::Duration::from_secs(301);
    let expire = CommandClaimRequest {
        agent_id: agent.id.clone(),
        holder: "worker".into(),
        now: crate::rfc3339_at(late_at),
        expires_at: crate::rfc3339_at(late_at + std::time::Duration::from_secs(5)),
    };
    assert!(store.claim_next_command(expire).await.unwrap().is_none());
    let (claim, proof) = claim_for_ready(&store, agent).await;
    super::interruption_tests::assert_stop_retry(
        &store,
        AgentStopRequest {
            target: agent.into(),
            reason: AgentStopReason::Owner,
            requested_at: at.clone(),
        },
    )
    .await;
    let cancelled = store.get_command(id).await.unwrap().unwrap();
    assert!(store.lock().agents[&agent.id]
        .conversation
        .first_message
        .as_ref()
        .unwrap()
        .is_terminal());
    assert_eq!(cancelled.status, AgentResponseStatus::Cancelled);
    assert_eq!(cancelled.receipt, original.receipt);
    assert_eq!(
        store
            .get_admitted_command(&original.scope(), &original.key_sha256)
            .await
            .unwrap(),
        Some(cancelled)
    );
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Superseded
    );
    let mut later = super::super::agent_admission_tests::admission("after-stop");
    later.event_at.clone_from(&at);
    let input = FirstMessageRecord::new("after-stop", "Later message", at.clone()).unwrap();
    let next = {
        let mut state = store.lock();
        let current = state.agents.get_mut(&agent.id).unwrap();
        current.status = AgentStatus::Ready;
        current.work.settle(at.clone());
        current.requested_stop_reason = None;
        current.conversation.conversation_id = Some("restarted-conversation".into());
        current.conversation.runtime_generation = Some(1);
        let current = current.clone();
        stage_first_command(
            &mut state,
            &later,
            &current,
            &later.creation_key,
            (AgentCommandId::generate(), AgentResponseId::generate()),
            &input,
        )
        .unwrap()
    };
    let later_claim = CommandClaimRequest {
        agent_id: agent.id.clone(),
        holder: "worker".into(),
        now: at,
        expires_at: crate::rfc3339_at(now + std::time::Duration::from_secs(5)),
    };
    assert_eq!(
        store
            .claim_next_command(later_claim)
            .await
            .unwrap()
            .unwrap()
            .receipt,
        next.receipt
    );
}

pub(super) async fn claim_for_ready(
    store: &InMemorySandboxStore,
    agent: &Agent,
) -> (
    crate::sandbox::store::AgentStartupClaim,
    crate::sandbox::store::AgentStartupReady,
) {
    use crate::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
    use crate::sandbox::store::AgentWorkerStore;
    let shard_id = crate::sandbox_shard_id(agent.sandbox_id.as_str());
    let scope = WorkScope {
        member_instance_id: "startup-worker",
        protocol: PROTOCOL_VERSION,
        buckets: &[shard_id],
        placement_revision: 1,
    };
    let candidate = ScopedCandidate {
        id: agent.id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        shard_id,
        placement_revision: 1,
    };
    let claim = store
        .claim_in(&scope, &candidate, std::time::SystemTime::now(), None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .unwrap();
    let proof = fixture_startup_proof(store, &claim);
    (claim, proof)
}

#[tokio::test]
async fn profile_reuse_keeps_original_first_command_attribution() {
    use crate::sandbox::agent_io::AgentCommandStore;
    use crate::sandbox::store::{AgentStartupPublication, AgentWorkerStore};
    use crate::sandbox::{FirstMessagePurpose, FirstMessageRecord};

    for ready in [false, true] {
        let store = super::super::agent_admission_tests::ready_store(2).await;
        let existing = store
            .admit_agent(super::super::agent_admission_tests::admission("profile"))
            .await
            .unwrap();
        let agent = &existing.creation().agent;
        if ready {
            bind_fixture_runtime(store.lock().sandboxes.get_mut(&agent.sandbox_id).unwrap());
            let (claim, proof) = claim_for_ready(&store, agent).await;
            assert_eq!(
                store
                    .publish_startup_ready(&claim, &proof, &crate::now_rfc3339())
                    .await
                    .unwrap(),
                AgentStartupPublication::Committed
            );
        }
        let mut admission = super::super::agent_admission_tests::admission("profile-reuse");
        admission.origin = AgentOrigin::Trigger {
            trigger_id: "trg_fixture".into(),
            launch_id: "lch_fixture".into(),
        };
        let actor = ResourceActor::Trigger {
            subject: admission.owner.clone(),
            launch_id: crate::LaunchId("lch_fixture".into()),
        };
        admission.created_by = Some(actor.clone());
        let mut prompt = FirstMessageRecord::new(
            admission.creation_key.clone(),
            "Review the profile.",
            admission.event_at.clone(),
        )
        .unwrap();
        prompt.purpose = Some(FirstMessagePurpose::Setup);
        admission.first_message = Some(prompt);
        let result = store
            .admit_agent_reusing_profile(admission.clone())
            .await
            .unwrap();
        assert_eq!(result.creation().agent.id, agent.id);
        let initial = store.lock().agent_commands.values().next().unwrap().clone();
        assert_eq!(pending_startup(&store.lock(), &initial), !ready);
        let envelope = &initial.receipt.envelope;
        assert_eq!(envelope.actor, actor);
        assert_eq!(envelope.source.kind, AgentSourceKind::Trigger);
        assert_eq!(
            store.get_command(&envelope.command_id).await.unwrap(),
            Some(initial.clone())
        );

        let replay = store
            .admit_agent_reusing_profile(admission.clone())
            .await
            .unwrap();
        assert_eq!(replay.creation(), result.creation());
        admission.first_message.as_mut().unwrap().purpose = Some(FirstMessagePurpose::Task);
        assert!(matches!(
            store.admit_agent_reusing_profile(admission).await,
            Err(SandboxStoreError::AgentCreationConflict)
        ));
        let mut other = super::super::agent_admission_tests::admission("profile-other-reuse");
        other.origin = AgentOrigin::Trigger {
            trigger_id: "trg_fixture".into(),
            launch_id: "lch_other".into(),
        };
        other.created_by = Some(ResourceActor::Trigger {
            subject: other.owner.clone(),
            launch_id: crate::LaunchId("lch_other".into()),
        });

        other.first_message = Some(
            FirstMessageRecord::new(
                other.creation_key.clone(),
                "Do not replace accepted input.",
                other.event_at.clone(),
            )
            .unwrap(),
        );
        assert_eq!(
            store
                .admit_agent_reusing_profile(other)
                .await
                .unwrap()
                .creation()
                .agent
                .id,
            agent.id
        );
        assert_eq!(store.lock().agent_commands.len(), 1);
    }
}

pub(in crate::sandbox::store::memory) fn fixture_authority(
    id: &AgentId,
    member: &str,
) -> std::sync::Arc<crate::agent_ownership::Authority> {
    use crate::agent_ownership::{Authority, OwnershipToken, PROTOCOL_VERSION};
    let token = OwnershipToken {
        agent_id: id.clone(),
        instance_id: member.into(),
        epoch: 11,
        protocol: PROTOCOL_VERSION,
    };
    let until = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
    Authority::new(token, until)
}
