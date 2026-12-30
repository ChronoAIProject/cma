use std::sync::Arc;

use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::sandbox_controls::atomic_pause_revive::{RetainedPause, RetainedPauseCause};
use crate::store::sandbox_mongo::{commit_transaction, CommitOutcome};
use crate::store::sandbox_transactions::ApplyError;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    SandboxCheckpointMutation, SandboxLifecycleAgentScope, SandboxLifecycleCommand,
    SandboxLifecycleCommandStore, SandboxLifecycleExecutionStore, SandboxLifecycleMutation,
    SandboxMutationGuard,
};
use layer2_core::sandbox::{
    Agent, AgentLogKind, RuntimeBinding, SandboxBackgroundCheckpointPlan, SandboxCheckpointRef,
    SandboxReviveCause,
};
use layer3_adapter::{
    CheckpointReceipt, HomeSnapshotConversationIdentity, HomeSnapshotExportConversation,
    HomeSnapshotExportJobObservation, HomeSnapshotExportJobPhase, HomeSnapshotExportJobReceipt,
    HomeSnapshotExportReceipt, HomeSnapshotObservation, HomeSnapshotReceipt, HomeSnapshotRequest,
    HomeSnapshotViewObservation, HomeSnapshotViewReceipt, WriterState,
};
use mongodb::ClientSession;

use super::*;
#[path = "parent_readiness_wake_tests.rs"]
mod parent_readiness_wake_tests;
#[path = "sandbox_lifecycle_wake_tests.rs"]
mod wake_tests;

pub(super) mod commit_tests;
pub(super) mod failed_result_tests;
mod reopen_deadline_tests;
pub(super) use reopen_deadline_tests::{disable_commit_failpoint, lose_commit_acknowledgement};

// Stored archive evidence for fixtures that exercise historical reads.
pub(in crate::store) fn checkpoint_for_agents(
    agents: &[Agent],
    epoch: u64,
) -> SandboxCheckpointRef {
    let captures = agents
        .iter()
        .map(|agent| {
            use layer2_core::sandbox::SandboxCheckpointConversation;
            use layer3_adapter::ConversationSnapshot;
            use sha2::{Digest, Sha256};

            let archive = format!("archive-{}-{epoch}", agent.id).into_bytes();
            let conversation_id = agent.conversation.conversation_id.clone().unwrap();
            SandboxCheckpointConversation::new(
                agent.id.clone(),
                &conversation_id,
                ConversationSnapshot {
                    conversation_id: conversation_id.clone(),
                    archive_sha256: format!("{:x}", Sha256::digest(&archive)),
                    archive,
                },
            )
            .unwrap()
        })
        .collect::<Vec<_>>();
    SandboxCheckpointRef::seal(
        &CheckpointReceipt {
            epoch,
            object_reference: format!("checkpoints/sandbox-{epoch}"),
            sha256: format!("{epoch:064x}"),
            writers: WriterState::Held,
        },
        &captures,
        NOW,
    )
    .unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn repeated_pause_custody_preserves_parked_agents_and_the_latest_offline_archive() {
    let (client, name) = database("lifecycle_recapture").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (mut parent, agents) = active_pause_fixture(&store, "recapture").await;
    let original = &agents[0];
    let mut already_parked = original.clone();
    already_parked
        .transition(AgentStatus::Paused, NOW.into(), None)
        .unwrap();
    store
        .save_agent(original.revision, already_parked.clone())
        .await
        .unwrap();
    let parked_log = store.agent_log(&original.id, 0, 10).await.unwrap();
    for _ in 0..2 {
        let (claimed, mutation) = ready_offline_publication(&store, &parent, &agents, NOW).await;
        store
            .publish_sandbox_checkpoint(mutation.clone())
            .await
            .unwrap();
        parent = store.get_sandbox(&claimed.id).await.unwrap().unwrap();
        assert_eq!(parent, mutation.sandbox);
        let mut cleaned = parent.clone();
        let at = NOW.to_owned();
        cleaned
            .claim_background_checkpoint("export-worker".into(), at.clone(), MINUTE.into())
            .unwrap();
        save_export_progress(&store, &parent, cleaned.clone()).await;
        let fence = export_fence(&cleaned);
        let mut next = cleaned.clone();
        next.complete_background_checkpoint_cleanup("export-worker", fence, at)
            .unwrap();
        save_export_progress(&store, &cleaned, next.clone()).await;
        parent = next;
    }
    let mut session = client.start_session().await.unwrap();
    let (session, pausing, lease) = stage_pause(&store, &mut session, &parent, "recapture", NOW)
        .await
        .unwrap();
    assert!(matches!(
        commit_transaction(session).await,
        CommitOutcome::Committed
    ));
    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(
        reopened.get_sandbox(&parent.id).await.unwrap(),
        Some(pausing.clone())
    );
    let mut stale = client.start_session().await.unwrap();
    assert!(matches!(
        stage_pause(&reopened, &mut stale, &parent, "recapture-stale", NOW).await,
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
    stale.abort_transaction().await.unwrap();
    assert_eq!(
        reopened.get_agent(&original.id).await.unwrap(),
        Some(already_parked)
    );
    assert_eq!(
        reopened.agent_log(&original.id, 0, 10).await.unwrap(),
        parked_log
    );
    assert_parked_cohort(&reopened, &agents[1..], &lease).await;
    assert_eq!(
        pausing.lifecycle.checkpoints.latest.as_ref().unwrap().epoch,
        2
    );
    assert!(pausing.lifecycle.checkpoints.previous.is_none());
    assert_eq!(
        reopened
            .checkpoints
            .count_documents(doc! {
                "sandbox_id": parent.id.as_str(), "record.epoch": 1_i64,
            })
            .await
            .unwrap(),
        0
    );
    let events = reopened.sandbox_events(&parent.id, 0, 100).await.unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(
                event.kind,
                SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Active,
                    to: SandboxStatus::Pausing,
                }
            ))
            .count(),
        1
    );
    client.database(&name).drop().await.unwrap();
}

/// Pause a fresh Active Sandbox whose Agents the caller prepared, and return
/// each original Agent with its parked row and stored log.
async fn pause_prepared_agents(
    suffix: &str,
    prepare: impl Fn(&mut Agent),
) -> Vec<(Agent, Agent, Vec<layer2_core::sandbox::AgentLogEntry>)> {
    let (client, name) = database(&format!("lifecycle_{suffix}")).await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (parent, agents) = active_pause_fixture_with(&store, suffix, prepare).await;
    let mut session = client.start_session().await.unwrap();
    let (session, _, _) = stage_pause(&store, &mut session, &parent, suffix, NOW)
        .await
        .unwrap();
    assert!(matches!(
        commit_transaction(session).await,
        CommitOutcome::Committed
    ));
    let mut parked = Vec::new();
    for original in agents {
        let stored = store.get_agent(&original.id).await.unwrap().unwrap();
        assert_eq!(stored.status, AgentStatus::Paused);
        let log = store.agent_log(&stored.id, 0, 10).await.unwrap();
        assert_eq!(log.last().unwrap().seq, stored.conversation.last_seq);
        assert!(matches!(
            log.last().unwrap().kind,
            AgentLogKind::StatusChanged {
                from: AgentStatus::Ready,
                to: AgentStatus::Paused,
            }
        ));
        parked.push((original, stored, log));
    }
    client.database(&name).drop().await.unwrap();
    parked
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn pause_admission_forgets_a_write_the_outgoing_runtime_cannot_report() {
    use layer2_core::sandbox::{AgentOperationIntent, AgentOperationRecord};

    let parked = pause_prepared_agents("unresolved", |agent| {
        let payload_sha256 = "a".repeat(64);
        let intent = AgentOperationIntent::SendMessage { payload_sha256 };
        let unresolved = AgentOperationRecord::new(1, 1, 1, intent, NOW.into()).unwrap();
        agent.conversation.operation = Some(unresolved);
    })
    .await;
    for (original, parked, log) in parked {
        assert_eq!(
            parked.conversation.operation, None,
            "a parked Agent must not keep a write that blocks dispatch"
        );
        assert_eq!(log.len() as u64, original.conversation.last_seq + 1);
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn pause_admission_fails_a_first_message_the_outgoing_runtime_cannot_complete() {
    use layer2_core::sandbox::{FirstMessageDelivery, FirstMessageRecord};

    let parked = pause_prepared_agents("firstmessage", |agent| {
        let mut first = FirstMessageRecord::new("origin", "do the task", NOW).unwrap();
        first.fence_dispatch(1, 1, NOW.into()).unwrap();
        first.mark_execution_observed(NOW.into()).unwrap();
        agent.conversation.first_message = Some(first);
    })
    .await;
    for (original, parked, log) in parked {
        let first = parked.conversation.first_message.as_ref().unwrap();
        assert_eq!(
            first.state,
            FirstMessageDelivery::Failed,
            "a parked Agent must not keep a first message that blocks later messages"
        );
        assert_eq!(log.len() as u64, original.conversation.last_seq + 2);
        assert!(matches!(
            log[log.len() - 2].kind,
            AgentLogKind::FirstMessageChanged {
                state: FirstMessageDelivery::Failed,
                ..
            }
        ));
    }
}

pub(in crate::store) async fn active_pause_fixture(
    store: &MongoSandboxStore,
    suffix: &str,
) -> (Sandbox, Vec<Agent>) {
    active_pause_fixture_with(store, suffix, |_| {}).await
}

async fn active_pause_fixture_with(
    store: &MongoSandboxStore,
    suffix: &str,
    prepare: impl Fn(&mut Agent),
) -> (Sandbox, Vec<Agent>) {
    let mut parent = sandbox(&format!("sbx_lifecycle_{suffix}"));
    parent.name = format!("lifecycle-{suffix}");
    parent.status = SandboxStatus::Active;
    let home = super::native_home_fixture::native_home(&parent.id);
    let pool = home.native_pool.as_ref().unwrap();
    parent.runtime = Some(RuntimeBinding {
        boot_id: Some("a".repeat(32)),
        runtime_id: crate::sandbox::native_retire::original_native_runtime_id(&home).unwrap(),
        runtime_version: pool.request.pool.spec.image.uri.clone(),
        provision_generation: Some(1),
        bound_at: NOW.into(),
    });
    parent.credential.current.as_mut().unwrap().expires_at = "2099-01-01T00:00:00Z".into();
    parent.lifecycle.home = Some(Box::new(home));
    parent.lifecycle.runtime_generation_high_water = 1;
    parent.work = SandboxWorkState::settled(NOW.into());
    store.create_sandbox(parent.clone()).await.unwrap();
    let mut agents = ["a", "b"]
        .map(|label| {
            let mut agent = crate::store::sandbox_maintenance::mongo_integration_tests::ready_agent(
                &parent,
                &format!("agt_{suffix}_{label}"),
            );
            agent.work = AgentWorkState::settled(NOW.into());
            prepare(&mut agent);
            agent
        })
        .to_vec();
    for agent in &mut agents {
        store.insert_retained_history_fixture(agent, NOW).await;
        store.install_segmented_control_fixture(agent).await;
    }
    (parent, agents)
}

impl MongoSandboxStore {
    /// Stage Op 6, its parked Agents, and the exact active-turn cutoffs in
    /// one transaction. The caller adds the control receipt or policy fence
    /// before committing and wakes the scheduler only after confirmation.
    pub(in crate::store) async fn stage_retained_pause_with_agents<'session>(
        &self,
        scope: crate::store::agent_log_segments::transaction_scope::TransactionScope<'session>,
        expected: &Sandbox,
        request: RetainedPause<'_>,
    ) -> Result<(&'session mut ClientSession, Sandbox, ActiveOpLease), ApplyError> {
        self.stage_retained_pause_with_agents_at(scope, expected, request, None)
            .await
    }
}

pub(in crate::store) async fn stage_pause<'session>(
    store: &MongoSandboxStore,
    session: &'session mut ClientSession,
    parent: &Sandbox,
    operation_id: &str,
    at: &str,
) -> Result<(&'session mut ClientSession, Sandbox, ActiveOpLease), ApplyError> {
    let scope = TransactionScope::start(session)
        .await
        .map_err(ApplyError::Driver)?;
    stage_pause_in_scope(store, scope, parent, operation_id, at).await
}

pub(in crate::store) async fn stage_pause_in_scope<'session>(
    store: &MongoSandboxStore,
    scope: TransactionScope<'session>,
    parent: &Sandbox,
    operation_id: &str,
    at: &str,
) -> Result<(&'session mut ClientSession, Sandbox, ActiveOpLease), ApplyError> {
    store
        .stage_retained_pause_with_agents(
            scope,
            parent,
            RetainedPause {
                operation_id,
                owner_member: "fixture-worker",
                owner_epoch: 1,
                at,
                cause: RetainedPauseCause::Manual,
                notice: None,
            },
        )
        .await
}

pub(in crate::store) async fn assert_parked_cohort(
    store: &MongoSandboxStore,
    agents: &[Agent],
    lease: &ActiveOpLease,
) {
    for original in agents {
        let parked = store.get_agent(&original.id).await.unwrap().unwrap();
        assert_eq!(parked.status, AgentStatus::Paused);
        assert_eq!(parked.revision, original.revision + 1);
        let child = parked.operation_lease().unwrap();
        assert_eq!(child.op_id, lease.op_id);
        assert_eq!(child.op_kind, MajorOpKind::PauseSandbox);
        assert_eq!(child.phase, OpExecPhase::Executing);
        assert!(child.op_fence > original.operation_lease().map_or(0, |prior| prior.op_fence));
        let log = store.agent_log(&parked.id, 0, 10).await.unwrap();
        assert_eq!(log.len() as u64, original.conversation.last_seq + 1);
        assert_eq!(log.last().unwrap().seq, parked.conversation.last_seq);
        assert!(matches!(
            log.last().unwrap().kind,
            AgentLogKind::StatusChanged {
                from: AgentStatus::Ready,
                to: AgentStatus::Paused,
            }
        ));
    }
}

pub(in crate::store) async fn ready_offline_publication(
    store: &MongoSandboxStore,
    parent: &Sandbox,
    agents: &[Agent],
    at: &str,
) -> (Sandbox, SandboxCheckpointMutation) {
    let runtime = parent.runtime.clone().unwrap();
    let epoch = parent.next_checkpoint_epoch().unwrap();
    let request = HomeSnapshotRequest {
        capture_id: format!("{}-checkpoint-{epoch}", parent.id),
        epoch,
        home: parent
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .unwrap(),
        snapshot_class: "fixture-snapshot".into(),
    };
    let plan = SandboxBackgroundCheckpointPlan {
        snapshot: request.clone(),
        image: runtime.runtime_version.clone(),
        runtime,
        conversations: agents
            .iter()
            .map(|agent| HomeSnapshotConversationIdentity {
                agent_id: agent.id.to_string(),
                conversation_id: agent.conversation.conversation_id.clone().unwrap(),
            })
            .collect(),
    };
    let mut current = parent.clone();
    current
        .begin_background_checkpoint(plan, at.into())
        .unwrap();
    save_export_progress(store, parent, current.clone()).await;

    let mut progress = current
        .lifecycle
        .background_checkpoint
        .as_ref()
        .unwrap()
        .progress
        .clone();
    progress.snapshot = Some(HomeSnapshotObservation {
        receipt: HomeSnapshotReceipt {
            capture_id: request.capture_id.clone(),
            request_sha256: request.computed_sha256(),
            snapshot_reference: format!("snapshot-{epoch}"),
            snapshot_generation: format!("snapshot-uid-{epoch}"),
        },
        captured_at: Some(at.into()),
        ready: true,
    });
    advance_export(store, &mut current, progress.clone(), at).await;
    let export = current
        .lifecycle
        .background_checkpoint
        .as_ref()
        .unwrap()
        .export_request()
        .unwrap();
    let digest = export.computed_sha256().unwrap();
    let view = HomeSnapshotViewObservation {
        receipt: HomeSnapshotViewReceipt {
            request_sha256: digest.clone(),
            volume_reference: format!("cma-view-{}", &digest[..52]),
            volume_generation: "view-uid".into(),
        },
        bound_volume: None,
    };
    progress.view = Some(view.clone());
    advance_export(store, &mut current, progress.clone(), at).await;
    let job = current
        .lifecycle
        .background_checkpoint
        .as_ref()
        .unwrap()
        .job_request()
        .unwrap();
    let digest = job.computed_sha256().unwrap();
    let mut bound_view = view;
    bound_view.bound_volume = Some("derived-disk".into());
    progress.job = Some(HomeSnapshotExportJobObservation {
        receipt: HomeSnapshotExportJobReceipt {
            request_sha256: digest.clone(),
            pod_reference: format!("cma-export-{}", &digest[..48]),
            pod_generation: "pod-uid".into(),
        },
        view: bound_view,
        phase: HomeSnapshotExportJobPhase::Ready,
    });
    advance_export(store, &mut current, progress.clone(), at).await;
    let digest = format!("{:064x}", request.epoch);
    let receipt = HomeSnapshotExportReceipt {
        request_sha256: export.computed_sha256().unwrap(),
        checkpoint: CheckpointReceipt {
            epoch,
            object_reference: format!("home-{digest}.cma"),
            sha256: digest,
            writers: WriterState::Resumed,
        },
        archive_bytes: 42,
        conversations: export
            .conversations
            .iter()
            .cloned()
            .map(|identity| HomeSnapshotExportConversation {
                identity,
                archive_sha256: "c".repeat(64),
            })
            .collect(),
    };
    progress.uploaded = Some(receipt.clone());
    advance_export(store, &mut current, progress, at).await;
    claim_export(store, &mut current, at).await;
    let checkpoint = SandboxCheckpointRef::seal_export(&export, &receipt).unwrap();
    let mut next = current.clone();
    next.publish_background_checkpoint(
        checkpoint.clone(),
        "export-worker",
        export_fence(&current),
        at.into(),
    )
    .unwrap();
    let mutation = SandboxCheckpointMutation {
        guard: SandboxMutationGuard::capture(&current),
        sandbox: next,
        agents: vec![],
        nonblocking: true,
        checkpoint,
        appended_at: at.into(),
    };
    (current, mutation)
}

fn export_fence(current: &Sandbox) -> u64 {
    current
        .lifecycle
        .background_checkpoint
        .as_ref()
        .unwrap()
        .work
        .lease
        .as_ref()
        .unwrap()
        .fence
}

async fn claim_export(store: &MongoSandboxStore, current: &mut Sandbox, at: &str) {
    let mut next = current.clone();
    next.claim_background_checkpoint("export-worker".into(), at.into(), work_lease_deadline())
        .unwrap();
    save_export_progress(store, current, next.clone()).await;
    *current = next;
}

async fn advance_export(
    store: &MongoSandboxStore,
    current: &mut Sandbox,
    progress: layer2_core::sandbox::SandboxBackgroundCheckpointProgress,
    at: &str,
) {
    claim_export(store, current, at).await;
    let mut next = current.clone();
    next.advance_background_checkpoint(
        progress,
        "export-worker",
        export_fence(current),
        at.into(),
        at.into(),
    )
    .unwrap();
    save_export_progress(store, current, next.clone()).await;
    *current = next;
}

async fn save_export_progress(store: &MongoSandboxStore, current: &Sandbox, next: Sandbox) {
    store
        .commit_sandbox_lifecycle(SandboxLifecycleMutation {
            guard: SandboxMutationGuard::capture(current),
            appended_at: next.updated_at.clone(),
            sandbox: next,
            agents: vec![],
            agent_scope: SandboxLifecycleAgentScope::Touched,
            events: vec![],
        })
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retirement_result_uses_atomic_admission_on_every_replica_after_retry_and_restart() {
    use layer2_core::sandbox::SandboxLifecycleResult;
    let (client, name) = database("retirement_result").await;
    let first = MongoSandboxStore::open(&client, &name)
        .await
        .unwrap()
        .enable_agent_ownership("fixture-retirement".into())
        .await
        .unwrap();
    let before = sandbox("sbx_result");
    first.create_sandbox(before.clone()).await.unwrap();
    assert!(first
        .retirement_admitted_at(&before.id)
        .await
        .unwrap()
        .is_none());
    let retiring = first
        .admit_operator_retirement(&before, MINUTE)
        .await
        .unwrap();
    let now = std::time::UNIX_EPOCH
        + std::time::Duration::from_secs(layer2_core::seconds_from_rfc3339(MINUTE).unwrap() + 90);
    let original = SandboxLifecycleResult::observe(&retiring, Some(MINUTE), now, true).unwrap();
    let lease = retiring.in_flight_operation().unwrap();
    let takeover = lease
        .take_over("fixture-retirement-retry".into(), lease.lease_until_ms)
        .unwrap();
    let update = first.sandboxes.update_one(
        doc! {
            "_id": before.id.as_str(),
            "status": "retiring",
            "op_lease": mongodb::bson::serialize_to_document(lease).unwrap(),
        },
        doc! { "$set": { "op_lease": mongodb::bson::serialize_to_document(&takeover).unwrap() } },
    ).await.unwrap();
    assert_eq!(update.modified_count, 1);
    for _ in 0..2 {
        let replica = MongoSandboxStore::open(&client, &name).await.unwrap();
        let timestamp = replica.retirement_admitted_at(&before.id).await.unwrap();
        assert_eq!(timestamp.as_deref(), Some(MINUTE));
        let stored = replica.get_sandbox(&before.id).await.unwrap().unwrap();
        assert_eq!(stored.in_flight_operation(), Some(&takeover));
        assert_eq!(
            SandboxLifecycleResult::observe(&stored, timestamp.as_deref(), now, true).unwrap(),
            original
        );
    }
    client.database(&name).drop().await.unwrap();
}
