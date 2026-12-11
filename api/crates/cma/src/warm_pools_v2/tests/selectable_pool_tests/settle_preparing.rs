use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    time::Duration,
};

use axum::http::{Method, StatusCode};
use layer2_core::warm_pool::{LaneCandidateRelease, WarmPoolStatus};
use mongodb::{
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
};
use serde_json::Value;
use tokio::sync::oneshot;

use super::{created, fixture, Fixture, PoolStore, LANE, MEMBER, WARM_POOL_TARGETS_V2};
use crate::warm_pools_v2::{
    ports::{now_ms, CandidateStage, PoolTargetRecord},
    reconciler::{PoolStep, PoolTargetReconciler},
    tests::fakes::FakeWake,
};

fn controller(f: &Fixture) -> PoolTargetReconciler {
    PoolTargetReconciler::new(
        f.store.clone(),
        f.control.clone(),
        Arc::new(FakeWake::default()),
    )
}

// Both Configure commands commit before the target worker's first pass.
async fn replace(f: &Fixture) -> (Value, PoolTargetRecord) {
    f.seed_serving().await;
    let (status, receipt) = f.create(2500, "first").await;
    assert_eq!(status, StatusCode::ACCEPTED, "{receipt}");
    let id = receipt["id"].as_str().unwrap();
    created(f, 3500, "second").await;
    f.reconcile(id).await;
    let row = f.store.pool_target(id).await.unwrap().unwrap();
    assert_eq!(row.target.status, WarmPoolStatus::Preparing);
    assert_eq!(row.target.operator_replicas, Some(0));
    assert_eq!(row.target.target_replicas, 0);
    assert_eq!(f.control.state().pools[id].desired, 0);
    (receipt, row)
}

async fn admin_row(f: &Fixture, id: &str) -> Value {
    let (status, list) =
        fixture::send(&f.admin, Method::GET, fixture::POOLS, "list", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == id)
        .unwrap()
        .clone()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn replaced_converged_definition_becomes_active_at_zero() {
    let f = Fixture::start().await;
    let (receipt, row) = replace(&f).await;
    let id = row.target.pool_id.as_str();
    let lanes = [f.lane().await];
    let before = admin_row(&f, id).await;
    assert_eq!(before["status"], "disabled");
    let writes = f.control.state().reconciles;
    let (a, b) = (controller(&f), controller(&f));
    let (a, b) = tokio::join!(
        a.reconcile(&row, &lanes, "worker-a", now_ms()),
        b.reconcile(&row, &lanes, "worker-b", now_ms()),
    );
    let settled = f.store.pool_target(id).await.unwrap().unwrap();
    assert_eq!(
        settled.target.status,
        WarmPoolStatus::Active,
        "replaced converged definition becomes Active at zero"
    );
    assert!(matches!(
        (a.unwrap(), b.unwrap()),
        (PoolStep::Activated, PoolStep::Lost) | (PoolStep::Lost, PoolStep::Activated)
    ));
    assert_eq!(settled.revision, row.revision + 1);
    assert_eq!(settled.target.target_replicas, 0);
    assert_eq!(f.control.state().reconciles, writes);
    let after = admin_row(&f, id).await;
    assert_eq!(after["status"], "disabled");
    assert_eq!(after["current_runtime"], false);
    let receipts = f.rows("operation_claims").await;
    let (status, replay) = f.create(2500, "first").await;
    assert!(matches!(status, StatusCode::OK | StatusCode::ACCEPTED));
    assert_eq!(replay, receipt);
    assert_eq!(f.rows("operation_claims").await, receipts);
    assert_eq!(f.lane().await, lanes[0]);
    let count = f.rows(WARM_POOL_TARGETS_V2).await.len();
    assert_eq!(created(&f, 2500, "first-again").await, id);
    f.reconcile(id).await;
    f.control.set_ready(id, 2);
    assert_eq!(admin_row(&f, id).await["status"], "ready");
    assert_eq!(f.rows(WARM_POOL_TARGETS_V2).await.len(), count);
    f.db.drop().await.unwrap();
}

// Pause after the transition's snapshot read and before its first target write.
async fn race(stage: bool) {
    let (entered, paused) = oneshot::channel();
    let (resume, proceed) = mpsc::channel();
    let armed = Arc::new(AtomicBool::new(false));
    let hold = armed.clone();
    let stop = Mutex::new(Some((entered, proceed)));
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        let CommandEvent::Started(e) = event else {
            return;
        };
        if !hold.load(Ordering::Acquire)
            || e.command.get_str("update").ok() != Some(WARM_POOL_TARGETS_V2)
        {
            return;
        }
        let status = e
            .command
            .get_array("updates")
            .ok()
            .and_then(|u| u.first()?.as_document()?.get_document("u").ok())
            .and_then(|u| u.get_document("$set").ok()?.get_str("status").ok());
        if status != Some("active") {
            return;
        }
        let gate = stop.lock().unwrap().take();
        if let Some((entered, proceed)) = gate {
            entered.send(()).unwrap();
            tokio::task::block_in_place(|| proceed.recv_timeout(Duration::from_secs(30))).unwrap();
        }
    }));
    let f = Fixture::with_client(mongodb::Client::with_options(options).unwrap()).await;
    let (_, record) = replace(&f).await;
    let id = &record.target.pool_id;
    let lane = f.lane().await;
    let worker = controller(&f);
    let row = record.clone();
    let lanes = [lane.clone()];
    armed.store(true, Ordering::Release);
    let task = tokio::spawn(async move { worker.reconcile(&row, &lanes, MEMBER, now_ms()).await });
    tokio::time::timeout(Duration::from_secs(30), paused)
        .await
        .unwrap()
        .unwrap();

    if stage {
        let now = now_ms();
        let candidate = LaneCandidateRelease::new(
            id.clone(),
            record.configuration.spec.image.uri.clone(),
            lane.next_release_seq().unwrap(),
            now,
        )
        .unwrap();
        assert!(f
            .store
            .stage_lane_candidate(&CandidateStage {
                lane: LANE,
                expected_release_seq: lane.release_seq,
                candidate: &candidate,
                configuration: &record.configuration,
                isolation_profile_sha256: &record.target.isolation_profile_sha256,
                target_replicas: 0,
                owner_member: "stage-worker",
                now_ms: now,
            })
            .await
            .unwrap());
        assert_eq!(
            f.store.pool_target(id).await.unwrap().unwrap().revision,
            record.revision
        );
    } else {
        assert_eq!(created(&f, 2500, "reselect").await, *id);
    }
    let winner = f.store.pool_target(id).await.unwrap().unwrap();
    let winner_lane = f.lane().await;
    resume.send(()).unwrap();
    assert_eq!(task.await.unwrap().unwrap(), PoolStep::Lost);
    assert_eq!(f.store.pool_target(id).await.unwrap().unwrap(), winner);
    assert_eq!(f.lane().await, winner_lane);
    assert_eq!(winner.target.status, WarmPoolStatus::Preparing);
    if stage {
        assert_eq!(winner_lane.candidate.as_ref().unwrap().pool_id, *id);
        f.reconcile(id).await;
        assert_eq!(f.store.pool_target(id).await.unwrap().unwrap(), winner);
    } else {
        assert_eq!(winner.target.target_replicas, 2);
    }
    f.db.drop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn reselect_wins_over_stale_settlement() {
    race(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn candidate_stage_wins_even_when_the_target_revision_is_unchanged() {
    race(true).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn settlement_waits_for_the_exact_binding_and_zero_ready() {
    let f = Fixture::start().await;
    let (_, record) = replace(&f).await;
    let id = record.target.pool_id.as_str();
    let worker = controller(&f);
    let lanes = [f.lane().await];
    let original = f.control.state().pools[id].clone();
    for stale in ["pool UID", "template UID", "deleting", "Ready member"] {
        let mut cached = original.clone();
        let binding = cached.binding.as_mut().unwrap();
        match stale {
            "pool UID" => binding.uid.push_str("-replacement"),
            "template UID" => binding.template_uid.push_str("-replacement"),
            "deleting" => cached.deleting = true,
            _ => cached.ready = 1,
        }
        f.control.state().pools.insert(id.into(), cached);
        assert_eq!(
            worker
                .reconcile(&record, &lanes, MEMBER, now_ms())
                .await
                .unwrap(),
            PoolStep::Steady,
            "{stale}"
        );
        assert_eq!(f.store.pool_target(id).await.unwrap().unwrap(), record);
    }
    f.control.state().pools.insert(id.into(), original);
    assert_eq!(
        worker
            .reconcile(&record, &lanes, MEMBER, now_ms())
            .await
            .unwrap(),
        PoolStep::Activated
    );
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn an_older_zero_must_be_confirmed_on_the_live_binding() {
    let f = Fixture::start().await;
    f.seed_serving().await;
    let id = created(&f, 2500, "A").await;
    let id = &id;
    f.disable(id).await;
    f.reconcile(id).await;
    let earlier_zero = f.control.state().pools[id].clone();
    assert_eq!(earlier_zero.desired, 0);
    assert_eq!(created(&f, 2500, "enable-A").await, *id);
    f.reconcile(id).await;
    assert_eq!(f.control.state().pools[id].desired, 2);
    created(&f, 3500, "B").await;
    f.reconcile(id).await;
    let record = f.store.pool_target(id).await.unwrap().unwrap();
    let lanes = [f.lane().await];
    let worker = controller(&f);
    {
        let mut state = f.control.state();
        let mut live = state.pools[id].clone();
        assert_eq!(live.desired, 0);
        assert_eq!(live.binding, earlier_zero.binding);
        assert!(live.op_fence > earlier_zero.op_fence);
        live.ready = 1;
        state.live_pools.insert(id.clone(), live);
        state.pools.insert(id.clone(), earlier_zero);
    }
    worker
        .reconcile(&record, &lanes, MEMBER, now_ms())
        .await
        .unwrap();
    assert_eq!(
        f.store
            .pool_target(id)
            .await
            .unwrap()
            .unwrap()
            .target
            .status,
        WarmPoolStatus::Preparing,
        "an earlier zero cannot settle the current resize"
    );
    // No-op reconciles legitimately keep the lower provider fence.
    f.control.state().live_pools.get_mut(id).unwrap().ready = 0;
    assert_eq!(
        worker
            .reconcile(&record, &lanes, MEMBER, now_ms())
            .await
            .unwrap(),
        PoolStep::Activated
    );
    f.db.drop().await.unwrap();
}
