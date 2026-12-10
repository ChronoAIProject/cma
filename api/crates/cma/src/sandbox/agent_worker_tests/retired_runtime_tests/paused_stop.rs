use super::super::cleanup_scheduling_tests::ScopedDeleteFixture;
use super::*;
use crate::sandbox::agent_worker::ScheduleOutcome;
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication, RetirementReceipt,
};
use crate::sandbox::worker::fenced_timeout::{Confirmed, Outcome};
use crate::store::{
    outbox_debts::{AttemptResult, ClaimOutcome, DebtPayload, WriteDisposition},
    MongoSandboxStore,
};
use layer2_core::agent_ownership::{AgentPlacementTarget, WorkScope};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{AgentControlResult, AgentControlStoreError, AgentStopRequest};
use layer2_core::sandbox::{
    SandboxCheckpointConversation, SandboxCheckpointRef, SandboxHomeRecovery,
};
use layer3_adapter::{CheckpointReceipt, ConversationSnapshot, WriterState};
use sha2::{Digest, Sha256};

pub(super) async fn ready_agent(fixture: &ScopedDeleteFixture, key: &str) -> Agent {
    let admitted = fixture.harness.admit(key, Vec::new()).await;
    let candidate = fixture.candidate(&admitted.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let ready = fixture.harness.stored(&admitted.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert!(ready.operation_lease().is_none());
    ready
}

pub(super) async fn park_parent(
    harness: &Harness<MongoSandboxStore>,
    agent: &Agent,
    checkpoint: bool,
) {
    let stamp = layer2_core::now_rfc3339();
    if agent.status == AgentStatus::Ready {
        let mut paused = agent.clone();
        paused
            .transition(AgentStatus::Paused, stamp.clone(), None)
            .unwrap();
        harness
            .store
            .save_agent(agent.revision, paused)
            .await
            .unwrap();
    }
    let mut sandbox = harness
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let revision = sandbox.revision;
    if checkpoint {
        let archive = b"retained conversation".to_vec();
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
        sandbox.lifecycle.checkpoints.latest = Some(
            SandboxCheckpointRef::seal(
                &CheckpointReceipt {
                    epoch: 1,
                    object_reference: "checkpoint/paused".into(),
                    sha256: "a".repeat(64),
                    writers: WriterState::Resumed,
                },
                &[conversation],
                stamp.clone(),
            )
            .unwrap(),
        );
    } else {
        // Contract 4 retains the attached home without an archive checkpoint.
        // Seed that exact authority before persisting a Paused parent.
        let home = sandbox
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .unwrap();
        sandbox.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
            home_identity: home.identity().unwrap(),
            source_generation: sandbox.lifecycle.runtime_generation_high_water,
            resume_pause: None,
        }));
    }
    sandbox.status = SandboxStatus::Paused;
    sandbox.runtime = None;
    // This fixture isolates one outstanding provider obligation: the original home.
    sandbox.credential.current = None;
    sandbox.credential.delivered = false;
    sandbox.updated_at = stamp;
    sandbox.revision += 1;
    harness.store.save_sandbox(revision, sandbox).await.unwrap();
}

pub(super) async fn seal_retirement(store: &MongoSandboxStore, agent: &Agent) -> RetirementReceipt {
    let request = RetireRequest {
        sandbox_id: &agent.sandbox_id,
        owner: &agent.owner,
        op_id: "fixture-retire",
        member: "fixture-retirement-worker",
        now_ms: mongodb::bson::DateTime::now().timestamp_millis(),
    };
    let mut wakes = 0;
    let outcome = store
        .seal_retirement_with_wake(&request, |id, _| {
            assert_eq!(id, &agent.sandbox_id);
            wakes += 1;
        })
        .await
        .unwrap();
    assert_eq!(wakes, 1);
    let RetirementOutcome::Sealed(receipt) = outcome else {
        panic!("expected fresh retirement");
    };
    receipt
}

pub(super) async fn publish_retirement(
    store: &MongoSandboxStore,
    receipt: &RetirementReceipt,
) -> RetirementPublication {
    store
        .publish_retirement(
            &RetireTarget {
                sandbox_id: &receipt.sandbox_id,
                owner: &receipt.owner,
                op_id: &receipt.op_id,
                write_fence: receipt.op_fence,
            },
            mongodb::bson::DateTime::now().timestamp_millis(),
            Duration::from_secs(60),
        )
        .await
        .unwrap()
}

pub(super) async fn release_original_home(
    harness: &Harness<MongoSandboxStore>,
    receipt: &RetirementReceipt,
) {
    assert!(harness
        .adapter
        .runtime_inventory()
        .await
        .unwrap()
        .iter()
        .all(|runtime| runtime.sandbox_id != receipt.sandbox_id.as_str()));
    let shard = layer2_core::sandbox_shard_id(receipt.sandbox_id.as_str());
    let now = mongodb::bson::DateTime::now().timestamp_millis();
    let store = harness.store.outbox_debts();
    let due = store.due_in(&[shard], now, 8).await.unwrap();
    let debt = due
        .iter()
        .find(|debt| {
            debt.sandbox_id == receipt.sandbox_id.as_str()
                && debt.kind == layer2_core::CompensationDebtKind::HomeStorageRelease
        })
        .expect("the original home stays owed after sealing");
    assert_eq!(debt.origin_fence, Some(receipt.op_fence));
    let DebtPayload::Home(home) = &debt.payload else {
        panic!("expected the exact original single home");
    };
    let ClaimOutcome::Claimed(claim) = store
        .claim_in(debt, "fixture-home-release", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("the original home obligation must be claimable");
    };
    let parent = harness
        .store
        .get_sandbox(&receipt.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let original = parent.lifecycle.home.as_ref().expect("retained home");
    assert_eq!(home.home, original.request);
    assert_eq!(home.receipt, original.receipt);
    // Inject the exact storage acknowledgement at the outbox boundary.
    let evidence_id = debt
        .effect_key("release_home", &home.home.volume_id)
        .expect("numbered home release")
        .to_string();
    assert_eq!(
        store
            .finish_claim(
                &claim,
                AttemptResult::Settled { evidence_id },
                mongodb::bson::DateTime::now().timestamp_millis(),
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(layer2_core::OutboxStatus::Settled)
    );
}

pub(super) fn stop_request(agent: &Agent, reason: AgentStopReason) -> AgentStopRequest {
    AgentStopRequest {
        target: AgentControlTarget::from(agent),
        reason,
        requested_at: layer2_core::now_rfc3339(),
    }
}

pub(super) fn stop_lease(agent: &Agent) -> &ActiveOpLease {
    assert_eq!(agent.status, AgentStatus::Stopping);
    let lease = agent.operation_lease().expect("admitted Stop custody");
    assert_eq!(lease.op_kind, MajorOpKind::StopAgent);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    lease
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn owner_stop_before_retirement_survives_worker_restart_and_preserves_original_reason() {
    let fixture = ScopedDeleteFixture::new().await;
    let harness = &fixture.harness;
    let ready = ready_agent(&fixture, "pending-owner-stop").await;
    let request = stop_request(&ready, AgentStopReason::Owner);
    let stopping = harness
        .store
        .schedule_agent_stop(request.clone())
        .await
        .unwrap()
        .into_agent();
    let original_lease = stop_lease(&stopping).clone();
    let before = harness.backend.requests().await;
    let peer = MongoSandboxStore::open(fixture.database.client(), fixture.database.name())
        .await
        .unwrap();
    assert_eq!(
        peer.schedule_agent_stop(request)
            .await
            .unwrap()
            .into_agent(),
        stopping
    );
    assert!(matches!(
        peer.schedule_agent_stop(stop_request(&stopping, AgentStopReason::SandboxRetired))
            .await,
        Err(AgentControlStoreError::StopReasonConflict)
    ));
    assert_eq!(
        stop_lease(&harness.stored(&ready.id).await),
        &original_lease
    );
    assert_eq!(harness.backend.requests().await, before);

    let candidate = fixture.candidate(&ready.id).await;
    let authority = fixture
        .coordinator
        .acquire_target(&AgentPlacementTarget {
            agent_id: candidate.id.clone(),
            sandbox_id: candidate.sandbox_id.clone(),
        })
        .await
        .unwrap()
        .unwrap();
    let registry = Arc::new(LiveAgentRegistry::default());
    let replacement = AgentWorker::new(
        AgentWorkerDependencies {
            store: harness.store.clone(),
            adapter: harness.adapter.clone(),
            skills: Arc::new(EmptyAgentSkillResolver),
            registry: registry.clone(),
            updates: harness.updates.clone(),
            operations: AgentOperationService::new(harness.store.clone(), registry),
        },
        AgentWorkerConfig::new(&authority.token.instance_id, DEPLOYMENT_ID),
    );
    let controls = replacement.mongo_controls(harness.store.clone());
    let scope = WorkScope {
        member_instance_id: &authority.token.instance_id,
        protocol: authority.token.protocol,
        buckets: std::slice::from_ref(&candidate.shard_id),
        placement_revision: candidate.placement_revision,
    };
    authority
        .run(async {
            let claim = controls
                .claim_control_in(&scope, &candidate, SystemTime::now(), None)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(claim.context.lease.op_id, original_lease.op_id);
            assert_eq!(
                claim.context.lease.originating_fence(),
                original_lease.originating_fence()
            );
            assert_eq!(
                controls.confirm_claim(&claim).await.unwrap(),
                Confirmed::Applied(())
            );
            assert_eq!(
                controls.run_control(&claim).await.unwrap(),
                Outcome::Published
            );
        })
        .await
        .unwrap();
    let stopped = harness.stored(&ready.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(stopped.stop_reason, Some(AgentStopReason::Owner));
    assert_eq!(
        stopped.conversation.conversation_id,
        ready.conversation.conversation_id
    );
    assert_eq!(stopped.work.original_open, ready.work.original_open);
    assert!(stopped.operation_lease().is_none());

    park_parent(harness, &stopped, true).await;
    harness.adapter.teardown(&harness.runtime).await.unwrap();
    let requests = harness.backend.requests().await;
    seal_retirement(&peer, &stopped).await;
    let deleted = harness.stored(&ready.id).await;
    assert_eq!(deleted.status, AgentStatus::Deleted);
    assert_eq!(deleted.stop_reason, Some(AgentStopReason::Owner));
    assert_eq!(deleted.stopped_at, stopped.stopped_at);
    assert_eq!(
        deleted.conversation.conversation_id,
        stopped.conversation.conversation_id
    );
    assert_eq!(harness.backend.requests().await, requests);

    assert!(matches!(
        peer.schedule_agent_stop(stop_request(&deleted, AgentStopReason::SandboxRetired))
            .await,
        Err(AgentControlStoreError::StatusConflict {
            status: AgentStatus::Deleted
        })
    ));
    assert_eq!(harness.stored(&ready.id).await, deleted);
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_after_pause_preserves_history_without_recreating_runtime() {
    let fixture = ScopedDeleteFixture::new().await;
    let harness = &fixture.harness;
    let ready = ready_agent(&fixture, "paused-retirement").await;
    park_parent(harness, &ready, true).await;
    let paused = harness.stored(&ready.id).await;
    assert!(matches!(
        harness
            .store
            .schedule_agent_stop(stop_request(&paused, AgentStopReason::SandboxRetired))
            .await,
        Err(AgentControlStoreError::StatusConflict {
            status: AgentStatus::Paused
        })
    ));
    let before = harness.store.agent_log(&ready.id, 0, 40).await.unwrap();
    harness.adapter.teardown(&harness.runtime).await.unwrap();
    let requests = harness.backend.requests().await;
    let seal = seal_retirement(&harness.store, &paused).await;
    assert_eq!(
        publish_retirement(&harness.store, &seal).await,
        RetirementPublication::Pending
    );
    let deleted = harness.stored(&ready.id).await;
    assert_eq!(deleted.status, AgentStatus::Deleted);
    assert_eq!(
        deleted.conversation.conversation_id,
        ready.conversation.conversation_id
    );
    assert_eq!(
        deleted.conversation.runtime_generation,
        ready.conversation.runtime_generation
    );
    assert_eq!(deleted.work.original_open, ready.work.original_open);
    let after = harness.store.agent_log(&ready.id, 0, 40).await.unwrap();
    assert!(after.starts_with(&before));
    assert!(matches!(
        after.last().map(|entry| &entry.kind),
        Some(AgentLogKind::Deleted)
    ));
    release_original_home(harness, &seal).await;
    assert!(matches!(
        publish_retirement(&harness.store, &seal).await,
        RetirementPublication::Retired { .. }
    ));
    assert_eq!(harness.backend.requests().await, requests);
    assert!(harness
        .adapter
        .runtime_inventory()
        .await
        .unwrap()
        .is_empty());
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retiring_agent_without_checkpoint_provenance_keeps_cleanup_pending() {
    let fixture = ScopedDeleteFixture::new().await;
    let harness = &fixture.harness;
    let ready = ready_agent(&fixture, "unproven-retirement").await;
    park_parent(harness, &ready, false).await;
    harness.adapter.teardown(&harness.runtime).await.unwrap();
    let seal = seal_retirement(&harness.store, &ready).await;
    assert_eq!(
        publish_retirement(&harness.store, &seal).await,
        RetirementPublication::Pending
    );
    let parent = harness
        .store
        .get_sandbox(&ready.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(parent.status, SandboxStatus::Retiring);
    assert!(parent.lifecycle.checkpoints.latest.is_none());
    assert!(parent.purge_after.is_none());
    assert_eq!(
        harness.stored(&ready.id).await.work.original_open,
        ready.work.original_open
    );
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retiring_sandbox_does_not_treat_a_missing_binding_as_provider_runtime_absence() {
    let fixture = ScopedDeleteFixture::new().await;
    let harness = &fixture.harness;
    let ready = ready_agent(&fixture, "runtime-still-present").await;
    park_parent(harness, &ready, true).await;
    let seal = seal_retirement(&harness.store, &ready).await;
    let parent = harness
        .store
        .get_sandbox(&ready.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert!(parent.runtime.is_none());
    assert_eq!(parent.status, SandboxStatus::Retiring);
    assert!(harness
        .adapter
        .runtime_inventory()
        .await
        .unwrap()
        .iter()
        .any(|runtime| runtime.sandbox_id == ready.sandbox_id.as_str()));
    assert_eq!(
        publish_retirement(&harness.store, &seal).await,
        RetirementPublication::Pending
    );
    let deleted = harness.stored(&ready.id).await;
    assert!(matches!(
        harness.store.schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&deleted),
            requested_at: layer2_core::now_rfc3339(),
        }).await.unwrap(),
        AgentControlResult::Existing(replayed) if replayed == deleted
    ));
    fixture.database.drop().await.unwrap();
}
