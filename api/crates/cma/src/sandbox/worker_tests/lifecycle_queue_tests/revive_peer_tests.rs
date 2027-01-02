use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::worker::fenced_timeout::Outcome;
use layer2_core::sandbox::store::SandboxEventStore;
use layer2_core::sandbox::SandboxEventKind;
use mongodb::bson::{self, doc, Document};

const PEER: &str = "CMA_TEST_REVIVE_ROLLBACK_PEER";
const DATABASE: &str = "CMA_TEST_REVIVE_ROLLBACK_DATABASE";
const SANDBOX: &str = "CMA_TEST_REVIVE_ROLLBACK_SANDBOX";
const PROVIDER_JOURNAL: &str = "CMA_TEST_REVIVE_ROLLBACK_PROVIDER_JOURNAL";

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set and a peer CMA test executable"]
async fn mixed_version_revive_rollback() {
    boxed(run_predecessor).await;
}

async fn run_predecessor() {
    let peer = std::fs::canonicalize(std::env::var_os(PEER).unwrap()).unwrap();
    assert_ne!(
        peer,
        std::env::current_exe().unwrap().canonicalize().unwrap()
    );
    let (client, database, store) = database().await;
    let store = Arc::new(store);
    let custody =
        Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &database).await);
    let (reviving, ctx) = boxed(|| admit_fixture(&store, &custody)).await;
    let sandbox = &reviving.id;
    let source = reviving.retained_runtime_binding().unwrap();
    let status = replacement_status(&reviving, &ctx);
    let adapter = Arc::new(RetainedRuntimeObservation {
        active_successor: Some(ctx.runtime_generation),
        reopen_runtime: Some(status.clone()),
        expected_resume_image: Some(source.runtime_version.clone()),
        ..Default::default()
    });
    let worker = retained_worker(store.clone(), adapter.clone()).await;
    let effects = retained_effects(&worker, store.clone(), adapter.clone(), custody.clone()).await;
    let receiver = Arc::new(RetainedFixtureReceiver {
        store: store.clone(),
    });
    worker
        .install_scoped_operations(store.clone(), SandboxReceiver(receiver), effects)
        .unwrap();
    let (handle, replacement) = placed(
        &store,
        &ctx,
        boxed(|| {
            worker.resume_retained_sandbox(
                &store,
                &ctx,
                &reviving,
                &source.runtime_version,
                ctx.runtime_generation,
                None,
            )
        }),
    )
    .await
    .unwrap();
    assert_eq!(replacement, status);
    let resume = store
        .read_revive_resume_replay(&ctx)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(handle, resume.runtime);
    assert!(store
        .read_revive_receiver_dispatch(&ctx)
        .await
        .unwrap()
        .is_none());

    let rows = client
        .database(&database)
        .collection::<Document>("sandboxes");
    let filter = doc! {"_id": sandbox.as_str(), "op_lease.op_id": &ctx.lease.op_id};
    let now_ms = store
        .sandbox_phases("reviving")
        .server_time_ms()
        .await
        .unwrap();
    assert_eq!(
        rows.update_one(
            filter.clone(),
            doc! {"$set": {"op_lease.deadline_at_ms": now_ms - 1}}
        )
        .await
        .unwrap()
        .modified_count,
        1,
    );
    // Lose the predecessor after the physical Suspend and before its absence observation.
    {
        let mut sweep = boxed(|| worker.run_due(SystemTime::now()));
        tokio::time::timeout(Duration::from_secs(25), async {
            tokio::select! {
                () = adapter.checking_absence.notified() => {}
                outcome = &mut sweep => panic!("rollback ended before compute absence: {outcome:?}"),
            }
        })
        .await
        .expect("predecessor must suspend the unrecorded replacement");
    }
    assert_eq!(*adapter.fenced_permit.lock().unwrap(), Some(resume.clone()));
    assert_eq!(adapter.resume_calls.load(Ordering::SeqCst), 1);
    assert_eq!(adapter.suspend_calls(), 1);
    assert_eq!(adapter.reopen_calls(), 0);
    let provider_journal = adapter.physical_transitions.lock().unwrap().clone();
    let [applied_resume, applied_suspend] = provider_journal.as_slice() else {
        panic!("expected one Resume and one Suspend");
    };
    assert_eq!(applied_resume, &resume);
    assert_eq!(applied_suspend.action, RuntimeTransitionAction::Suspend);
    assert_eq!(applied_suspend.generation, ctx.runtime_generation);
    assert_eq!(applied_suspend.runtime, handle);
    assert_eq!(
        store.get_sandbox(sandbox).await.unwrap().unwrap().status,
        SandboxStatus::Reviving
    );
    let rollback = store
        .read_admitted_sandbox_operation(sandbox, layer2_core::sandbox_shard_id(sandbox.as_str()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rollback.lease.phase, OpExecPhase::FencingRollback);
    let events_before = store.sandbox_events(sandbox, 0, 64).await.unwrap();
    assert!(!events_before.iter().any(rolled_back));

    assert_eq!(
        rows.update_one(filter, doc! {"$set": {"op_lease.lease_until_ms": 0_i64}})
            .await
            .unwrap()
            .modified_count,
        1,
    );
    let test = format!(
        "{}::resume_mixed_version_revive_rollback",
        module_path!().trim_start_matches("cma::"),
    );
    let output = tokio::time::timeout(
        Duration::from_secs(50),
        tokio::process::Command::new(peer)
            .args(["--ignored", "--exact", &test, "--nocapture"])
            .env(DATABASE, &database)
            .env(SANDBOX, sandbox.as_str())
            .env(
                PROVIDER_JOURNAL,
                serde_json::to_string(&provider_journal).unwrap(),
            )
            .kill_on_drop(true)
            .output(),
    )
    .await
    .expect("peer must take over through its ordinary due scan")
    .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("mixed-version Revive successor rolled back"),
        "peer failed: {stdout}\n{}",
        String::from_utf8_lossy(&output.stderr),
    );
    print!("{stdout}");

    let paused = store.get_sandbox(sandbox).await.unwrap().unwrap();
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert!(paused.runtime.is_none());
    assert_eq!(paused.lifecycle.home, reviving.lifecycle.home);
    assert_eq!(paused.credential, reviving.credential);
    let stopped = paused.retained_runtime_binding().unwrap();
    assert_eq!(stopped.runtime_id, source.runtime_id);
    assert_eq!(stopped.runtime_version, source.runtime_version);
    assert_eq!(stopped.provision_generation, Some(ctx.runtime_generation));
    assert!(stopped.boot_id.is_none());
    // The previous process can no longer settle this operation.
    let effects = retained_effects(&worker, store.clone(), adapter.clone(), custody).await;
    assert_eq!(
        admitted_effect(&worker, &store, &rollback, &effects)
            .await
            .unwrap(),
        Outcome::StaleFence,
    );
    assert_eq!(store.get_sandbox(sandbox).await.unwrap(), Some(paused));
    let events = store.sandbox_events(sandbox, 0, 64).await.unwrap();
    assert_eq!(&events[..events_before.len()], events_before.as_slice());
    assert_eq!(
        events[events_before.len()..]
            .iter()
            .filter(|event| rolled_back(event))
            .count(),
        1
    );
    client.database(&database).drop().await.unwrap();
    println!("mixed-version Revive predecessor read one terminal event");
}

#[tokio::test]
#[ignore = "subprocess of mixed_version_revive_rollback"]
async fn resume_mixed_version_revive_rollback() {
    boxed(run_successor).await;
}

async fn run_successor() {
    let database = std::env::var(DATABASE).unwrap();
    assert!(database.starts_with("cma_812_maintenance_"));
    let sandbox = SandboxId(std::env::var(SANDBOX).unwrap());
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
    let prior = store
        .read_admitted_sandbox_operation(&sandbox, layer2_core::sandbox_shard_id(sandbox.as_str()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(prior.lease.phase, OpExecPhase::FencingRollback);
    let rows = client
        .database(&database)
        .collection::<Document>("sandboxes");
    let filter = doc! {"_id": sandbox.as_str()};
    let before = rows.find_one(filter.clone()).await.unwrap().unwrap();
    let permits: Vec<RuntimeTransitionPermit> =
        serde_json::from_str(&std::env::var(PROVIDER_JOURNAL).unwrap()).unwrap();
    let [resume, suspend] = permits.as_slice() else {
        panic!("provider must have applied both permits")
    };
    // Reconstruct the external provider's observed state. MongoDB supplies custody.
    assert_eq!(
        before.get("op_runtime_transition_permit"),
        Some(&bson::serialize_to_bson(resume).unwrap()),
    );
    assert_eq!(
        before.get("op_revive_rollback_suspend_permit"),
        Some(&bson::serialize_to_bson(suspend).unwrap()),
    );
    let adapter = Arc::new(RetainedRuntimeObservation {
        active_successor: Some(prior.runtime_generation),
        suspended_generation: Mutex::new(Some(suspend.generation)),
        physical_transitions: Mutex::new(permits.clone()),
        ..Default::default()
    });
    let member = "fixture-revive-successor";
    let worker = retained_worker_for(store.clone(), adapter.clone(), member).await;
    let custody =
        Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &database).await);
    let effects = retained_effects(&worker, store.clone(), adapter.clone(), custody).await;
    let receiver = Arc::new(RetainedFixtureReceiver {
        store: store.clone(),
    });
    worker
        .install_scoped_operations(store.clone(), SandboxReceiver(receiver), effects)
        .unwrap();
    let routing = DispatchRouting::fixture_for(member);
    let mut sweep = worker.run_due_in(SystemTime::now(), &routing);
    tokio::time::timeout(Duration::from_secs(30), async {
        tokio::select! {
            () = adapter.checking_absence.notified() => {}
            outcome = &mut sweep => panic!("successor ended before checking compute absence: {outcome:?}"),
        }
        let waiting = store.get_sandbox(&sandbox).await.unwrap().unwrap();
        assert_eq!(waiting.status, SandboxStatus::Reviving);
        assert_eq!(*adapter.fenced_permit.lock().unwrap(), Some(resume.clone()));
        assert_eq!(adapter.absence_request.lock().unwrap().as_ref().unwrap().generation, suspend.generation);
        adapter.confirm_compute_absence();
        assert_eq!(sweep.await.unwrap(), 1);
    })
    .await.expect("ordinary due scan must complete rollback without a wake");
    assert_eq!(adapter.resume_calls.load(Ordering::SeqCst), 0);
    assert_eq!(adapter.suspend_calls(), 0);
    assert_eq!(adapter.reopen_calls(), 0);
    assert_eq!(*adapter.physical_transitions.lock().unwrap(), permits);
    let after = rows.find_one(filter).await.unwrap().unwrap();
    let lease = after.get_document("op_lease").unwrap();
    let fence = i64::try_from(prior.lease.op_fence + 1).unwrap();
    assert_eq!(lease.get_i64("op_fence").unwrap(), fence);
    assert_eq!(lease.get_str("owner_member").unwrap(), member);
    assert_eq!(lease.get_str("op_id").unwrap(), prior.lease.op_id);
    assert_eq!(
        lease.get_i64("deadline_at_ms").unwrap(),
        prior.lease.deadline_at_ms
    );
    let receipt = after.get_document("op_terminal_result").unwrap();
    assert_eq!(receipt.get_i64("op_fence").unwrap(), fence);
    assert_eq!(
        worker
            .run_due_in(SystemTime::now(), &routing)
            .await
            .unwrap(),
        0
    );
    println!("mixed-version Revive successor rolled back under fence {fence}");
}

fn rolled_back(event: &layer2_core::sandbox::SandboxEvent) -> bool {
    matches!(
        event.kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Reviving,
            to: SandboxStatus::Paused,
        }
    )
}
