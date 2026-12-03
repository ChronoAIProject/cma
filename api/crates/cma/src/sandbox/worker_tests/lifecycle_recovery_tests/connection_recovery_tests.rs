use super::*;

use crate::sandbox::agent_skills::{AgentSkillResolutionError, AgentSkillResolver};

use crate::sandbox::worker_tests::native_suspension_tests::{
    runtime_image as native_fixture_image, FencedNativeFixture,
};
use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
use layer2_core::sandbox::store::{AgentWorkerStore, MAX_PAGE_SIZE};
use layer2_core::sandbox::AgentOperationError;

struct RecoverySkills;
#[async_trait::async_trait]
impl AgentSkillResolver for RecoverySkills {
    async fn resolve(
        &self,
        _: &Sandbox,
        refs: &[layer2_core::profiles::SkillRef],
    ) -> Result<Vec<layer2_core::sandbox::ResolvedAgentSkill>, AgentSkillResolutionError> {
        Ok(refs
            .iter()
            .map(|reference| layer2_core::sandbox::ResolvedAgentSkill {
                source: reference.source,
                id: reference.id.clone(),
                name: None,
                version: reference.version.clone().unwrap(),
                archive_sha256: "a".repeat(64),
            })
            .collect())
    }
    fn runtime_skills(
        &self,
        material: &[layer2_core::sandbox::ResolvedAgentSkill],
    ) -> Result<Vec<layer3_adapter::AgentSkill>, AgentSkillResolutionError> {
        Ok(material
            .iter()
            .map(|skill| layer3_adapter::AgentSkill {
                id: skill.id.to_string(),
                name: skill.name.clone(),
                version: Some(skill.version.clone()),
                archive_sha256: skill.archive_sha256.clone(),
                source_url: "https://platform.example/skill.zip".into(),
            })
            .collect())
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn archived_revival_reconnects_on_another_replica_before_publishing_active() {
    Box::pin(recovery_scenario(false, false, false)).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_home_recovery_reconnects_without_an_archived_checkpoint() {
    Box::pin(recovery_scenario(true, false, false)).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn runtime_loss_during_revival_retries_then_recovers_the_retained_conversation() {
    Box::pin(recovery_scenario(true, true, false)).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn live_skill_pending_install_resumes_after_retained_revival_publishes_active() {
    Box::pin(recovery_scenario(true, false, true)).await;
}

async fn recovery_scenario(retained: bool, interrupt_revival: bool, pending_skill: bool) {
    let mut fixture = FencedNativeFixture::new().await;
    let image = native_fixture_image();
    let created = fixture.create_with_empty_bootstrap_roster().await;
    let now = start_time(&created);
    let mut active = fixture
        .drive(&created.id, SandboxStatus::Active, &image)
        .await;
    let adapter = fixture.adapter(&image);
    assert_eq!(active.runtime.as_ref().unwrap().runtime_version, image);
    crate::sandbox::runtime_attachment::adopt_bound_runtime(adapter.as_ref(), &active, "test")
        .await
        .unwrap();
    let mut agent = fixture.prepare_agent(&active, now, 1).await;
    if !retained {
        use layer2_core::sandbox::{SandboxCheckpointConversation, SandboxCheckpointRef};
        use layer3_adapter::{CheckpointReceipt, ConversationSnapshot, WriterState};
        use mongodb::bson::{self, doc, Document};
        use sha2::{Digest, Sha256};

        let archive = b"historical fixture conversation".to_vec();
        let conversation_id = agent.conversation.conversation_id.clone().unwrap();
        let conversation = SandboxCheckpointConversation::new(
            agent.id.clone(),
            conversation_id.clone(),
            ConversationSnapshot {
                conversation_id,
                archive_sha256: format!("{:x}", Sha256::digest(&archive)),
                archive,
            },
        )
        .unwrap();
        let checkpoint = SandboxCheckpointRef::seal(
            &CheckpointReceipt {
                epoch: 1,
                object_reference: "checkpoint/retained-connection-fixture".into(),
                sha256: "a".repeat(64),
                writers: WriterState::Resumed,
            },
            &[conversation],
            rfc3339_at(now),
        )
        .unwrap();
        let seeded = fixture.database().collection::<Document>("sandboxes")
            .update_one(
                doc! {"_id": active.id.as_str(), "status": "active"},
                doc! {"$set": {"record.lifecycle.checkpoints.latest": bson::serialize_to_document(&checkpoint).unwrap()}},
            )
            .await.unwrap();
        assert_eq!(seeded.modified_count, 1);
        active = fixture.stored(&active.id).await;
        assert_eq!(active.lifecycle.checkpoints.latest, Some(checkpoint));
    }
    if pending_skill {
        agent = AgentOperationService::new(
            fixture.store.clone(),
            Arc::new(LiveAgentRegistry::default()),
        )
        .install_skill(
            &caller("owner", [Capability::UseOwnSandboxes]),
            &agent.id,
            layer2_core::profiles::SkillRef {
                source: layer2_core::profiles::SkillSource::Ornn,
                id: layer2_core::SkillId::new("research"),
                version: Some("1.0".into()),
            },
        )
        .await
        .unwrap();
    }
    let recovery_at =
        wait_until(stamp_time(&active.updated_at).max(stamp_time(&agent.updated_at))).await;
    let reconciler = SandboxReconciler::new(
        fixture.store.clone(),
        adapter.clone(),
        Arc::new(fixture.policy()),
        "test".into(),
    );
    if retained {
        assert!(active.lifecycle.checkpoints.latest.is_none());
        fixture.backend().restart_process().await;
        if interrupt_revival {
            fixture.backend().lose_process().await;
        }
        reconciler.initialize(recovery_at).await.unwrap();
        assert_eq!(
            fixture.stored(&active.id).await.status,
            SandboxStatus::Reviving
        );
        let interrupted = fixture.store.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(interrupted.status, AgentStatus::Paused);
        assert!(!interrupted
            .work
            .receipts
            .iter()
            .any(|receipt| receipt.effect == AgentEffect::OpenConversation));
        if !interrupt_revival {
            // The boot drift triggers recovery. The stopped-source proof for
            // numbered Resume also requires the old Pod to be gone.
            fixture.backend().lose_process().await;
        }
    } else {
        assert_eq!(fixture.pause(&active).await.status, SandboxStatus::Paused);
        fixture
            .store
            .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
                active.id.clone(),
                active.owner.clone(),
                layer2_core::now_rfc3339(),
                SandboxReviveCause::ExplicitRequest,
            ))
            .await
            .unwrap();
    }
    let mut admitted = fixture.stored(&active.id).await;
    if retained && !interrupt_revival {
        // Startup admits runtime-loss Revive under "unclaimed"; a worker can
        // claim it only after that lease expires.
        wait_until(operation_available_at(
            admitted.in_flight_operation().unwrap(),
        ))
        .await;
    }
    let mut lost_receivers = Vec::new();
    let mut reopen_effects = Vec::new();
    if !retained || interrupt_revival {
        assert!(fixture
            .runtime_observations()
            .applied_reopen_effects()
            .is_empty());
        let interruptions = if interrupt_revival { 2 } else { 0 };
        for attempt in 0..=interruptions {
            let lose_process = attempt < interruptions;
            let (operation_id, reopened) =
                drive_reopen_receipt(&fixture, &admitted, &agent, &image, lose_process).await;
            reopen_effects.push((operation_id, reopened.clone()));
            if lose_process {
                let waiting = fixture.stored(&active.id).await;
                admitted =
                    recover_interrupted_revive(&fixture, &waiting, &agent, &reopened, &image).await;
                lost_receivers.push(reopened);
            }
        }
        assert_eq!(
            fixture
                .backend()
                .calls
                .snapshot()
                .iter()
                .filter(|call| call.as_str() == "resume")
                .count(),
            interruptions + 1
        );
    }
    let restored = fixture
        .drive(&active.id, SandboxStatus::Active, &image)
        .await;
    assert!(restored.in_flight_operation().is_none());
    assert_eq!(
        restored.operation_lease().unwrap().op_kind,
        MajorOpKind::ReviveSandbox
    );
    let settle_at = SystemTime::now();
    let agent_worker =
        creation_revival::retained_agent_worker(&fixture, &image, Arc::new(RecoverySkills)).await;
    let shard = layer2_core::sandbox_shard_id(active.id.as_str());
    let scope = WorkScope {
        member_instance_id: creation_revival::RETAINED_AGENT_MEMBER,
        protocol: PROTOCOL_VERSION,
        buckets: std::slice::from_ref(&shard),
        placement_revision: 1,
    };
    if pending_skill {
        let reopened = fixture.store.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(reopened.status, AgentStatus::Ready);
        assert!(reopened.work.pending_skill().is_some());
        assert_eq!(
            reopened.work.live_skills[0].status,
            layer2_core::sandbox::AgentSkillInstallStatus::Pending
        );
        let operations = AgentOperationService::new(
            fixture.store.clone(),
            Arc::new(LiveAgentRegistry::default()),
        );
        let dispatch = operations
            .send_message(
                &caller("owner", [Capability::UseOwnSandboxes]),
                &reopened.id,
                "Continue the recovered conversation".into(),
            )
            .await;
        assert!(matches!(
            dispatch,
            Err(AgentOperationError::StatusConflict {
                status: AgentStatus::Ready,
            })
        ));
        assert_eq!(
            fixture.store.get_agent(&agent.id).await.unwrap(),
            Some(reopened)
        );
        assert!(Box::pin(agent_worker.run_one(&agent.id, settle_at))
            .await
            .unwrap());
    } else {
        let discovery = fixture
            .store
            .live_agent_connections_in(&scope, None, MAX_PAGE_SIZE)
            .await
            .unwrap();
        let [candidate] = discovery.candidates.as_slice() else {
            panic!("expected one recovered Agent in the current scope");
        };
        assert!(discovery.next.is_none());
        assert_eq!(candidate.id.agent_id, agent.id);
        assert!(candidate.id.recovery_eligible);
        let durable = fixture.store.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(candidate.id.revision, durable.revision);
        assert_eq!(
            candidate.id.conversation_id,
            durable.conversation.conversation_id.clone().unwrap()
        );
        assert_eq!(
            Some(candidate.id.runtime_generation),
            durable.conversation.runtime_generation
        );
    }
    assert_eq!(
        agent_worker
            .reconcile_connections_in(settle_at, &scope)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        agent_worker
            .reconcile_connections_in(SystemTime::now(), &scope)
            .await
            .unwrap(),
        0
    );
    let reconnected = fixture.store.get_agent(&agent.id).await.unwrap().unwrap();
    assert!(
        reconnected.work.is_settled(),
        "{:?}",
        fixture.store.agent_log(&agent.id, 0, 100).await.unwrap()
    );
    if pending_skill {
        assert_eq!(
            reconnected.work.live_skills[0].status,
            layer2_core::sandbox::AgentSkillInstallStatus::Installed
        );
        assert!(reconnected.work.live_skills[0].error.is_none());
    }
    assert_eq!(
        reconnected.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    let generation = restored
        .runtime
        .as_ref()
        .unwrap()
        .provision_generation
        .unwrap();
    let log = fixture.store.agent_log(&agent.id, 0, 100).await.unwrap();
    for lost in lost_receivers {
        let binding = restored.runtime.as_ref().unwrap();
        assert!(generation > lost.generation);
        assert_ne!(binding.boot_id.as_deref(), Some(lost.boot_id.as_str()));
        let observed = crate::sandbox::runtime_attachment::inspect_bound_runtime(
            fixture.adapter(&image).as_ref(),
            &restored,
            "test",
        )
        .await
        .unwrap()
        .1
        .unwrap();
        assert_eq!(observed.generation, generation);
        assert_eq!(Some(observed.boot_id), binding.boot_id);
        assert_eq!(observed.home_identity, lost.home_identity);
        assert!(!log.iter().any(|entry| matches!(
            &entry.kind,
            AgentLogKind::ConversationOpened { runtime_generation, .. }
                if *runtime_generation == lost.generation
        )));
    }
    let open = log.iter().filter(|entry| matches!(&entry.kind, AgentLogKind::ConversationOpened { conversation_id, runtime_generation } if Some(conversation_id) == agent.conversation.conversation_id.as_ref() && *runtime_generation == generation)).collect::<Vec<_>>();
    let [open] = open.as_slice() else {
        panic!("expected one retained conversation Open in the published generation");
    };
    assert_eq!(open.appended_at, restored.updated_at);
    assert_eq!(restored.status, SandboxStatus::Active);
    assert_eq!(restored.lifecycle.home, active.lifecycle.home);
    assert_eq!(restored.lifecycle.checkpoints, active.lifecycle.checkpoints);
    assert_eq!(
        restored.runtime.as_ref().unwrap().runtime_version,
        active.runtime.as_ref().unwrap().runtime_version
    );
    assert_eq!(reconnected.worktree_id, agent.worktree_id);
    if !reopen_effects.is_empty() {
        assert_eq!(
            fixture.runtime_observations().applied_reopen_effects(),
            reopen_effects
        );
    }
    fixture.finish().await;
}

async fn drive_reopen_receipt(
    fixture: &FencedNativeFixture,
    admitted: &Sandbox,
    agent: &Agent,
    image: &str,
    lose_process: bool,
) -> (String, RuntimeIdentity) {
    assert_eq!(admitted.status, SandboxStatus::Reviving);
    let lease = admitted.in_flight_operation().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::ReviveSandbox);
    let due = wait_until(operation_available_at(lease)).await;
    let (opened, release) = fixture.backend().pause_reopen_reply();
    let worker = fixture.worker(image);
    let mut attempt = worker.run_one(&admitted.id, due);
    let opened = tokio::select! {
        opened = opened => opened.unwrap(),
        result = &mut attempt => panic!("Revive did not reach the applied receipt: {result:?}"),
        () = tokio::time::sleep(Duration::from_secs(10)) => {
            panic!("Revive did not return a provider receipt")
        }
    };
    let physical = fixture
        .runtime_observations()
        .snapshot(&opened.pod)
        .await
        .unwrap();
    assert_eq!(
        opened.prior_agents, 0,
        "the receipt must open a fresh process"
    );
    assert_eq!(
        opened.operation_id,
        lease
            .effect_keys(admitted.id.as_str())
            .supervisor_operation_key("revive.restore_reopen_batch")
            .as_str()
    );
    assert!(physical.credential_delivered);
    assert_eq!(physical.agents.len(), 1);
    assert_eq!(
        physical.agents.values().next().unwrap(),
        &layer3_adapter::ConversationId::new(
            agent.conversation.conversation_id.as_deref().unwrap()
        ),
    );
    assert_eq!(opened.receiver.sandbox_id, admitted.id.as_str());
    assert_eq!(
        opened.receiver.generation,
        admitted.lifecycle.runtime_generation_high_water
    );
    let pending = fixture.stored(&admitted.id).await;
    assert_eq!(pending.status, SandboxStatus::Reviving);
    assert_eq!(pending.lifecycle.home, admitted.lifecycle.home);
    let pending_agent = fixture.store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(pending_agent.status, AgentStatus::Paused);
    if lose_process {
        fixture.backend().lose_process().await;
        assert!(fixture
            .runtime_observations()
            .snapshot(&opened.pod)
            .await
            .is_err());
    }
    release.send(()).unwrap();
    assert!(attempt.await.unwrap_or_else(|error| panic!(
        "Revive {} generation {} after receipt release (lost process: {lose_process}): {error:?}",
        lease.op_id, opened.receiver.generation,
    )),);
    if lose_process {
        let waiting = fixture.stored(&admitted.id).await;
        assert_eq!(waiting.status, SandboxStatus::Reviving);
        assert!(waiting.failure.is_none());
        assert_eq!(waiting.lifecycle.home, pending.lifecycle.home);
        assert_eq!(
            fixture.store.get_agent(&agent.id).await.unwrap(),
            Some(pending_agent.clone())
        );
        assert!(!fixture
            .worker(image)
            .run_one(&admitted.id, SystemTime::now())
            .await
            .unwrap());
        assert_eq!(fixture.stored(&admitted.id).await, waiting);
        assert_eq!(
            fixture.store.get_agent(&agent.id).await.unwrap(),
            Some(pending_agent)
        );
    }
    (opened.operation_id, opened.receiver)
}

async fn recover_interrupted_revive(
    fixture: &FencedNativeFixture,
    waiting: &Sandbox,
    agent: &Agent,
    lost: &RuntimeIdentity,
    image: &str,
) -> Sandbox {
    use layer2_core::sandbox::lifecycle::OpExecPhase;
    use layer2_core::sandbox::{store::SandboxEventStore, SandboxEventKind};

    let id = &waiting.id;
    let abandoned = waiting.in_flight_operation().unwrap();
    let deadline = SystemTime::UNIX_EPOCH
        + Duration::from_millis(u64::try_from(abandoned.deadline_at_ms).unwrap());
    wait_until(deadline.max(operation_available_at(abandoned))).await;
    assert_eq!(fixture.stored(id).await, *waiting);
    let parked = fixture.store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(parked.status, AgentStatus::Paused);
    let child_lease = parked.operation_lease().unwrap();
    assert_eq!(child_lease.op_id, abandoned.op_id);
    let replica = || {
        SandboxReconciler::new(
            fixture.store.clone(),
            fixture.adapter(image),
            Arc::new(fixture.policy()),
            "test".into(),
        )
        .with_dispatch_routing(
            fixture.store.sandbox_admission_routing().unwrap().clone(),
            fixture.store.clone(),
            false,
        )
        .with_revive_recovery_worker(fixture.worker(image))
    };
    let previous_events = fixture.store.sandbox_events(id, 0, 100).await.unwrap();
    let after = previous_events.last().unwrap().seq;
    assert!(replica().run_startup_binding_fixture().await.unwrap());
    let successor = fixture.stored(id).await;
    assert_eq!(successor.status, SandboxStatus::Reviving);
    let replacement = successor.in_flight_operation().unwrap();
    assert_ne!(replacement.op_id, abandoned.op_id);
    assert_eq!(replacement.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(replacement.phase, OpExecPhase::Executing);
    assert!(replacement.op_fence > abandoned.op_fence);
    assert_eq!(replacement.op_fence, replacement.originating_fence());
    assert!(successor.lifecycle.runtime_generation_high_water > lost.generation);
    let stopped = successor.retained_runtime_binding().unwrap();
    assert_eq!(stopped.provision_generation, Some(lost.generation));
    assert!(stopped.boot_id.is_none());
    assert_eq!(successor.lifecycle.home, waiting.lifecycle.home);
    let queued = fixture.store.get_agent(&agent.id).await.unwrap().unwrap();
    let retained_lease = queued.operation_lease().unwrap();
    assert_eq!(retained_lease.op_id, replacement.op_id);
    assert_eq!(retained_lease.op_fence, child_lease.op_fence + 1);
    let mut expected_child = parked.clone();
    expected_child.hydrate_operation_lease(Some(retained_lease.clone()));
    assert_eq!(queued, expected_child);
    let events = fixture.store.sandbox_events(id, after, 100).await.unwrap();
    assert_eq!(events.len(), 2);
    assert!(matches!(
        events[0].kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Reviving,
            to: SandboxStatus::Paused,
        }
    ));
    assert!(replica().run_startup_binding_fixture().await.unwrap());
    assert_eq!(fixture.stored(id).await, successor);
    assert_eq!(
        fixture.store.get_agent(&agent.id).await.unwrap(),
        Some(queued)
    );
    assert_eq!(
        fixture.store.sandbox_events(id, after, 100).await.unwrap(),
        events
    );
    successor
}

fn operation_available_at(lease: &layer2_core::sandbox::lifecycle::ActiveOpLease) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_millis(u64::try_from(lease.lease_until_ms).unwrap())
}

async fn wait_until(due: SystemTime) -> SystemTime {
    if let Ok(delay) = due.duration_since(SystemTime::now()) {
        tokio::time::sleep(delay).await;
    }
    SystemTime::now()
}
