use super::reopen_deadline_tests::{disable_commit_failpoint, lose_commit_acknowledgement};
use super::*;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, QuiescenceTarget,
};
use crate::store::sandbox_controls::atomic_pause_revive::SameImageRevive;
use layer2_core::sandbox::store::{
    SandboxLifecycleCommandDisposition, SandboxLifecycleCommandOutcome,
    SandboxLifecycleCommandResult,
};

#[path = "pause_receiver_tests.rs"]
mod pause_receiver_tests;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn lifecycle_commands_are_owner_bound_gap_free_and_concurrently_idempotent() {
    let (client, name) = database("lifecycle_command").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    store.install_sandbox_admission_routing_fixture().unwrap();
    let (active, agents) = active_pause_fixture(&store, "command").await;

    let command =
        SandboxLifecycleCommand::pause(active.id.clone(), active.owner.clone(), NOW.into(), None);
    let mut foreign = command.clone();
    foreign.owner = SubjectId("stranger".into());
    assert_eq!(
        store.schedule_sandbox_lifecycle(foreign).await,
        Err(SandboxStoreError::NotFound)
    );

    let results = futures_util::future::join_all(
        (0..16).map(|_| store.schedule_sandbox_lifecycle(command.clone())),
    )
    .await;
    let outcomes: Vec<_> = results
        .into_iter()
        .map(|result| match result.unwrap() {
            SandboxLifecycleCommandResult::Accepted(outcome) => outcome,
            outcome => panic!("identical Pause request was refused: {outcome:?}"),
        })
        .collect();
    let (scheduled, replayed): (Vec<_>, Vec<_>) = outcomes
        .iter()
        .partition(|outcome| outcome.disposition == SandboxLifecycleCommandDisposition::Scheduled);
    assert_eq!((scheduled.len(), replayed.len()), (1, 15));
    let pausing = scheduled[0].sandbox.clone();
    let replay = SandboxLifecycleCommandOutcome {
        sandbox: pausing.clone(),
        disposition: SandboxLifecycleCommandDisposition::AlreadyScheduled,
    };
    assert!(replayed.into_iter().all(|outcome| outcome == &replay));
    let lease = pausing.in_flight_operation().unwrap().clone();
    assert_eq!(
        store.get_sandbox(&active.id).await.unwrap(),
        Some(pausing.clone())
    );
    let previous_fence = active.operation_lease().map_or(0, |lease| lease.op_fence);
    assert_eq!(lease.op_fence, previous_fence + 1);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    assert_eq!(lease.op_kind, MajorOpKind::PauseSandbox);
    let operation_id =
        layer2_core::DeterministicKeyTree::new(active.id.as_str(), "lifecycle", active.revision)
            .supervisor_operation_key("pause.admit");
    assert_eq!(lease.op_id, operation_id.as_str());
    assert_eq!(pausing.revision, active.revision + 1);
    assert_parked_cohort(&store, &agents, &lease).await;
    let events = store.sandbox_events(&active.id, 0, 10).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].seq, 1);
    let admission_receipt = pause_admission_receipt(&store, &pausing, &events[0]).await;
    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(
        reopened.schedule_sandbox_lifecycle(command).await.unwrap(),
        SandboxLifecycleCommandResult::Accepted(replay)
    );
    assert_eq!(
        reopened.sandbox_events(&active.id, 0, 10).await.unwrap(),
        events
    );
    assert_eq!(
        pause_admission_receipt(&reopened, &pausing, &events[0]).await,
        admission_receipt
    );
    let ctx = pause_context(&pausing, lease.clone());
    let digest = "a".repeat(64);
    assert_eq!(
        publish_pause(&store, &ctx, &pausing, &digest)
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    assert_eq!(
        publish_pause(&store, &ctx, &pausing, &digest)
            .await
            .unwrap(),
        Confirmed::Replayed(())
    );

    let paused = store.get_sandbox(&active.id).await.unwrap().unwrap();
    let paused_binding = paused.retained_runtime_binding().unwrap();
    let mut session = client.start_session().await.unwrap();
    crate::store::sandbox_mongo::start_transaction(&mut session)
        .await
        .unwrap();
    let (reviving, next) = store
        .admit_same_image_revive(
            &mut session,
            &paused,
            SameImageRevive {
                operation_id: "revive-command",
                owner_member: "fixture-worker",
                owner_epoch: 1,
                cause: SandboxReviveCause::ExplicitRequest,
                at: MINUTE,
                pending_followup_update: None,
            },
        )
        .await
        .unwrap();
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
    assert_eq!(reviving.status, SandboxStatus::Reviving);
    assert_eq!(reviving.in_flight_operation(), Some(&next));
    assert_eq!(next.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(next.phase, OpExecPhase::Executing);
    assert_eq!(next.op_fence, lease.op_fence + 1);
    assert_eq!(
        reviving.lifecycle.runtime_generation_high_water,
        paused_binding.provision_generation.unwrap() + 1
    );
    assert_eq!(reviving.retained_runtime_binding(), Some(paused_binding));
    assert_eq!(reviving.lifecycle.home, paused.lifecycle.home);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn lifecycle_checkpoint_and_all_agent_phase_commit_atomically() {
    let (client, name) = database("lifecycle_execution").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (parent, agents) = active_pause_fixture(&store, "execution").await;
    let (_, export) = ready_offline_publication(&store, &parent, &agents, NOW).await;
    store
        .publish_sandbox_checkpoint(export.clone())
        .await
        .unwrap();
    assert!(store
        .sandbox_events(&parent.id, 0, 20)
        .await
        .unwrap()
        .is_empty());

    let mut session = client.start_session().await.unwrap();
    let (session, pausing, lease) = stage_pause(
        &store,
        &mut session,
        &export.sandbox,
        "atomic-pause",
        MINUTE,
    )
    .await
    .unwrap();
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap(),
        Some(export.sandbox)
    );
    for original in &agents {
        assert_eq!(
            store.get_agent(&original.id).await.unwrap(),
            Some(original.clone())
        );
        assert_eq!(
            store.agent_log(&original.id, 0, 10).await.unwrap().len() as u64,
            original.conversation.last_seq
        );
    }
    assert!(matches!(
        commit_transaction(session).await,
        CommitOutcome::Committed
    ));
    assert_eq!(pausing.in_flight_operation(), Some(&lease));
    assert_eq!(
        pausing.lifecycle.checkpoints.latest,
        Some(export.checkpoint)
    );
    assert_eq!(pausing.runtime, parent.runtime);
    assert_eq!(pausing.lifecycle.home, parent.lifecycle.home);
    assert_parked_cohort(&store, &agents, &lease).await;
    let events = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].seq, 1);
    assert_eq!(
        events[0].kind,
        layer2_core::sandbox::SandboxEventKind::StatusChanged {
            from: SandboxStatus::Active,
            to: SandboxStatus::Pausing,
        }
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn one_stale_agent_aborts_the_entire_lifecycle_phase() {
    let (client, name) = database("lifecycle_atomic_conflict").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (parent, agents) = active_pause_fixture(&store, "atomic").await;
    let mut session = client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    scope
        .find_one(&store.agents, doc! {"_id": agents[1].id.as_str()})
        .await
        .unwrap()
        .unwrap();
    // Reuse fences the selected Agent without rewriting its segmented log.
    let selected = doc! {"_id": agents[1].id.as_str()};
    let changed = store
        .agents
        .update_one(
            selected.clone(),
            doc! {"$inc": {"agent_reuse_admission_fence": 1_i64}},
        )
        .await
        .unwrap();
    assert_eq!(changed.modified_count, 1);
    let events = store.sandbox_events(&parent.id, 0, 20).await.unwrap();

    let result = stage_pause_in_scope(&store, scope, &parent, "pause-stale-child", MINUTE).await;
    match result {
        Err(ApplyError::Domain(SandboxStoreError::Conflict)) => {}
        Err(ApplyError::Driver(error)) if crate::store::sandbox_mongo::is_transient(&error) => {}
        _ => panic!("stale child must abort the entire Pause transaction"),
    }
    session.abort_transaction().await.unwrap();
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap(),
        Some(parent.clone())
    );
    let winner = store.agents.find_one(selected).await.unwrap().unwrap();
    assert_eq!(winner.get_i64("agent_reuse_admission_fence").unwrap(), 1);
    for original in &agents {
        assert_eq!(
            store.get_agent(&original.id).await.unwrap(),
            Some(original.clone())
        );
        assert_eq!(
            store.agent_log(&original.id, 0, 10).await.unwrap().len() as u64,
            original.conversation.last_seq
        );
    }
    assert_eq!(
        store.sandbox_events(&parent.id, 0, 20).await.unwrap(),
        events
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn offline_checkpoint_rejects_stale_runtime_and_missing_export_evidence() {
    let (client, name) = database("checkpoint_capture_guard").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    for stale_runtime in [false, true] {
        let suffix = if stale_runtime {
            "stale_runtime"
        } else {
            "missing_export"
        };
        let (parent, agents) = active_pause_fixture(&store, suffix).await;
        let (claimed, publication) = ready_offline_publication(&store, &parent, &agents, NOW).await;
        let mut current = claimed.clone();
        current.revision += 1;
        if stale_runtime {
            current.runtime.as_mut().unwrap().boot_id = Some("b".repeat(32));
        } else {
            current
                .lifecycle
                .background_checkpoint
                .as_mut()
                .unwrap()
                .progress
                .uploaded = None;
        }
        // Ordinary saves guard the export proof. Inject stale evidence at the
        // storage boundary to exercise the independent publication check.
        assert_eq!(
            store.save_sandbox(claimed.revision, current.clone()).await,
            Err(SandboxStoreError::Conflict)
        );
        let injected = store
            .sandboxes
            .update_one(
                doc! {"_id": claimed.id.as_str(), "revision": claimed.revision as i64},
                doc! {"$set": crate::store::sandboxes::sandbox_replacement_fields(&current).unwrap()},
            )
            .await
            .unwrap();
        assert_eq!(injected.modified_count, 1);
        let mut stale = publication.clone();
        stale.guard = SandboxMutationGuard::capture(&current);
        stale.sandbox.revision = current.revision + 1;
        let events = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
        assert!(matches!(
            store.publish_sandbox_checkpoint(stale).await,
            Err(SandboxStoreError::InvalidTransaction(_))
        ));
        assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), Some(current));
        assert_eq!(
            store.sandbox_events(&parent.id, 0, 20).await.unwrap(),
            events
        );
        assert_eq!(
            store
                .checkpoints
                .count_documents(doc! {"sandbox_id": parent.id.as_str()})
                .await
                .unwrap(),
            0
        );
        for original in &agents {
            assert_eq!(
                store.get_agent(&original.id).await.unwrap(),
                Some(original.clone())
            );
            assert_eq!(
                store.agent_log(&original.id, 0, 10).await.unwrap().len() as u64,
                original.conversation.last_seq
            );
        }
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn lifecycle_phase_reconciles_an_ambiguous_commit_without_duplicate_logs() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
        .expect("CHRONO_TEST_MONGODB_FAILPOINT_URI must name a failpoint-enabled replica set");
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let app_name = format!("cma-sandbox-lifecycle-{suffix}");
    let database = format!("cma_812_lifecycle_{suffix}");
    let admin = Client::with_uri_str(&uri).await.unwrap();
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app_name.clone());
    let client = Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&client, &database).await.unwrap();
    store.install_sandbox_admission_routing_fixture().unwrap();
    let (parent, agents) = active_pause_fixture(&store, "ambiguous").await;
    let command =
        SandboxLifecycleCommand::pause(parent.id.clone(), parent.owner.clone(), NOW.into(), None);
    let admin = admin.database("admin");
    let before_admission = lose_commit_acknowledgement(&admin, &app_name).await;
    let admission = store.schedule_sandbox_lifecycle(command.clone()).await;
    assert!(disable_commit_failpoint(&admin).await > before_admission);
    let SandboxLifecycleCommandResult::Accepted(admitted) = admission.unwrap() else {
        panic!("the admission commit must be recovered");
    };
    assert_eq!(
        admitted.disposition,
        SandboxLifecycleCommandDisposition::Scheduled
    );
    let pausing = admitted.sandbox;
    let lease = pausing.in_flight_operation().unwrap().clone();
    assert_eq!(
        lease.op_fence,
        parent.operation_lease().map_or(0, |lease| lease.op_fence) + 1
    );
    assert_eq!(pausing.revision, parent.revision + 1);
    assert_parked_cohort(&store, &agents, &lease).await;
    let events_before = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
    let [event] = events_before.as_slice() else {
        panic!("admission must publish exactly one event");
    };
    let receipt_before = pause_admission_receipt(&store, &pausing, event).await;
    let reopened = MongoSandboxStore::open(&client, &database).await.unwrap();
    assert_eq!(
        reopened.schedule_sandbox_lifecycle(command).await.unwrap(),
        SandboxLifecycleCommandResult::Accepted(SandboxLifecycleCommandOutcome {
            sandbox: pausing.clone(),
            disposition: SandboxLifecycleCommandDisposition::AlreadyScheduled,
        })
    );
    assert_eq!(
        reopened.sandbox_events(&parent.id, 0, 20).await.unwrap(),
        events_before
    );
    assert_eq!(
        pause_admission_receipt(&reopened, &pausing, event).await,
        receipt_before
    );
    let ctx = pause_context(&pausing, lease.clone());

    let before_publication = lose_commit_acknowledgement(&admin, &app_name).await;
    let receipt = "a".repeat(64);
    let outcome = publish_pause(&store, &ctx, &pausing, &receipt).await;
    assert!(disable_commit_failpoint(&admin).await > before_publication);

    assert!(matches!(
        outcome.unwrap(),
        Confirmed::Applied(()) | Confirmed::Replayed(())
    ));
    assert_eq!(
        publish_pause(&store, &ctx, &pausing, &receipt)
            .await
            .unwrap(),
        Confirmed::Replayed(())
    );
    assert_eq!(
        publish_pause(&store, &ctx, &pausing, &"b".repeat(64))
            .await
            .unwrap(),
        Confirmed::Superseded
    );
    assert_parked_cohort(&store, &agents, &lease).await;
    let stored = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(stored.status, SandboxStatus::Paused);
    assert_eq!(stored.revision, pausing.revision + 1);
    assert_eq!(stored.retained_runtime_binding(), parent.runtime.as_ref());
    let events = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
    assert_eq!(&events[..events_before.len()], events_before.as_slice());
    assert_eq!(events.len(), events_before.len() + 1);
    assert!(matches!(
        events.last().unwrap().kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Pausing,
            to: SandboxStatus::Paused,
        }
    ));
    client.database(&database).drop().await.unwrap();
}

async fn pause_admission_receipt(
    store: &MongoSandboxStore,
    pausing: &Sandbox,
    event: &SandboxEvent,
) -> String {
    let expected = SandboxEvent {
        sandbox_id: pausing.id.clone(),
        seq: 1,
        appended_at: NOW.into(),
        kind: SandboxEventKind::StatusChanged {
            from: SandboxStatus::Active,
            to: SandboxStatus::Pausing,
        },
    };
    assert_eq!(*event, expected);
    let expected_digest =
        layer2_core::profiles::content_digest(&(pausing, pausing.operation_lease(), &expected))
            .unwrap();
    let id = crate::store::sandbox_events::event_id(&event.sandbox_id, event.seq);
    let row = store
        .sandbox_events
        .find_one(doc! {"_id": id})
        .await
        .unwrap()
        .unwrap();
    let digest = row.get_str("lifecycle_command_receipt").unwrap();
    assert_eq!(digest, expected_digest);
    assert_eq!(
        crate::store::sandbox_events::read_event(&row).unwrap(),
        *event
    );
    digest.to_owned()
}

pub(in crate::store) fn pause_context(pausing: &Sandbox, lease: ActiveOpLease) -> OperationContext {
    let runtime = pausing.runtime.as_ref().unwrap();
    OperationContext {
        resource: OperationResource::Sandbox,
        sandbox_id: pausing.id.clone(),
        lease,
        owner_epoch: 1,
        attempt: 0,
        runtime_generation: runtime.provision_generation.unwrap(),
        quiescence_target: QuiescenceTarget::RetainedRuntime {
            runtime_id: runtime.runtime_id.clone(),
            boot_id: runtime.boot_id.clone().unwrap(),
            home_identity: pausing
                .retained_home_recovery()
                .unwrap()
                .home_identity
                .clone(),
        },
    }
}

pub(in crate::store) async fn publish_pause(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
    expected: &Sandbox,
    receipt: &str,
) -> Result<Confirmed<()>, SandboxStoreError> {
    store
        .publish_retained_pause(ctx, receipt, |current| {
            assert_eq!(current.runtime, expected.runtime);
            assert_eq!(
                current.retained_home_recovery(),
                expected.retained_home_recovery()
            );
            let mut next = current.clone();
            next.lifecycle.suspended_runtime = next.runtime.take().map(Box::new);
            next.transition(
                SandboxStatus::Paused,
                std::cmp::max(MINUTE, expected.updated_at.as_str()).into(),
                None,
            )
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            Ok(next)
        })
        .await
}
