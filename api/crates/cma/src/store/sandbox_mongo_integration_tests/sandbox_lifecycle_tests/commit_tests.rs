use super::*;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, QuiescenceTarget,
};
use crate::store::sandbox_controls::atomic_pause_revive::SameImageRevive;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn lifecycle_commands_are_owner_bound_gap_free_and_concurrently_idempotent() {
    let (client, name) = database("lifecycle_command").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (active, agents) = active_pause_fixture(&store, "command").await;

    let mut stranger = active.clone();
    stranger.owner = SubjectId("stranger".into());
    let mut session = client.start_session().await.unwrap();
    assert!(matches!(
        stage_pause(&store, &mut session, &stranger, "pause-foreign", NOW).await,
        Err(ApplyError::Domain(SandboxStoreError::NotFound))
    ));
    session.abort_transaction().await.unwrap();

    let results = futures_util::future::join_all((0..16).map(|_| async {
        let mut session = client.start_session().await.unwrap();
        match stage_pause(&store, &mut session, &active, "pause-command", NOW).await {
            Ok((session, pausing, lease)) => {
                assert!(matches!(
                    commit_transaction(session).await,
                    CommitOutcome::Committed
                ));
                Some((pausing, lease))
            }
            Err(ApplyError::Domain(SandboxStoreError::Conflict)) => {
                session.abort_transaction().await.unwrap();
                None
            }
            Err(ApplyError::Driver(error)) if crate::store::sandbox_mongo::is_transient(&error) => {
                session.abort_transaction().await.unwrap();
                None
            }
            Err(error) => panic!("guarded concurrent admission failed: {error:?}"),
        }
    }))
    .await;
    let (accepted, rejected): (Vec<_>, Vec<_>) = results.into_iter().partition(Option::is_some);
    assert_eq!((accepted.len(), rejected.len()), (1, 15));
    let (pausing, lease) = accepted.into_iter().flatten().next().unwrap();
    assert_eq!(
        store.get_sandbox(&active.id).await.unwrap(),
        Some(pausing.clone())
    );
    assert_eq!(lease.op_fence, 1);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    assert_eq!(lease.op_id, "pause-command");
    assert_eq!(pausing.revision, active.revision + 1);
    assert_parked_cohort(&store, &agents, &lease).await;
    let events = store.sandbox_events(&active.id, 0, 10).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].seq, 1);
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
    assert_eq!(
        events.iter().map(|event| event.seq).collect::<Vec<_>>(),
        [1, 2]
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
    let mut changed = agents[1].clone();
    changed.revision += 1;
    changed.updated_at = MINUTE.into();
    store
        .save_agent(agents[1].revision, changed.clone())
        .await
        .unwrap();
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
    for original in [&agents[0], &changed] {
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
        store
            .save_sandbox(claimed.revision, current.clone())
            .await
            .unwrap();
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
    let (parent, agents) = active_pause_fixture(&store, "ambiguous").await;
    let mut session = client.start_session().await.unwrap();
    let (session, pausing, lease) =
        stage_pause(&store, &mut session, &parent, "pause-uncertain", NOW)
            .await
            .unwrap();
    assert!(matches!(
        commit_transaction(session).await,
        CommitOutcome::Committed
    ));
    let ctx = pause_context(&pausing, lease.clone());
    let events_before = store.sandbox_events(&parent.id, 0, 20).await.unwrap();

    admin
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": {"times": 5_i32},
            "data": {
                "failCommands": ["commitTransaction"],
                "appName": &app_name,
                "writeConcernError": {
                    "code": 50_i32,
                    "codeName": "MaxTimeMSExpired",
                    "errmsg": "injected ambiguous lifecycle commit",
                },
            },
        })
        .await
        .unwrap();
    let receipt = "a".repeat(64);
    let outcome = publish_pause(&store, &ctx, &pausing, &receipt).await;
    admin
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": "off",
        })
        .await
        .expect("commit failpoint must be disabled before assertions");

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

fn pause_context(pausing: &Sandbox, lease: ActiveOpLease) -> OperationContext {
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

async fn publish_pause(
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
            next.transition(SandboxStatus::Paused, MINUTE.into(), None)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            Ok(next)
        })
        .await
}
