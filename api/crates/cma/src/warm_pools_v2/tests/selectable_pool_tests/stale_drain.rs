use std::{
    sync::{mpsc, Arc, Mutex},
    time::Duration,
};

use layer2_core::warm_pool::{WarmPoolMode, WarmPoolStatus};
use mongodb::{
    bson::{doc, Bson, Document},
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
};
use tokio::sync::oneshot;

use super::{created, Fixture, PoolStore, LANE_RELEASES, WARM_POOL_TARGETS_V2};
use crate::warm_pools_v2::{
    ports::now_ms,
    reconciler::{PoolStep, PoolTargetReconciler},
    tests::fakes::{FakeWake, MEMBER},
};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn legacy_drain_loses_to_reselection() {
    reselect_during_drain(WarmPoolMode::OperatorCustom, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn expired_cold_drain_loses_to_reselection() {
    reselect_during_drain(WarmPoolMode::OnDemandCold, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn legacy_row_without_a_revision_advances_on_selection() {
    reselect_during_drain(WarmPoolMode::OperatorCustom, true).await;
}

async fn reselect_during_drain(mode: WarmPoolMode, missing_revision: bool) {
    let (reached, decision) = oneshot::channel();
    let (release, resume) = mpsc::channel();
    let gate = Arc::new(Mutex::new(None::<String>));
    let armed = gate.clone();
    let signals = Mutex::new(Some((reached, resume)));
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        let CommandEvent::Started(e) = event else {
            return;
        };
        let cmd = &e.command;
        if cmd.get_str("find").ok() != Some(WARM_POOL_TARGETS_V2)
            || cmd.get_bool("startTransaction").ok() != Some(true)
        {
            return;
        }
        let mut id = armed.lock().unwrap();
        let Some(target) = id.as_deref() else { return };
        if cmd
            .get_document("filter")
            .and_then(|f| f.get_str("_id"))
            .ok()
            != Some(target)
        {
            return;
        }
        id.take();
        drop(id);
        // The drain decision is complete. The driver has not sent its first transaction read.
        let (reached, resume) = signals.lock().unwrap().take().unwrap();
        reached.send(()).unwrap();
        tokio::task::block_in_place(|| resume.recv_timeout(Duration::from_secs(30))).unwrap();
    }));

    let f = Fixture::with_client(mongodb::Client::with_options(options).unwrap()).await;
    f.seed_serving().await;
    let target = created(&f, 2000, "historical").await;
    f.reconcile(&target).await;
    f.control.set_ready(&target, 2);
    let prior = created(&f, 3000, "previous-selection").await;
    let cold = mode == WarmPoolMode::OnDemandCold;
    let ttl = if cold { Bson::Int64(1) } else { Bson::Null };
    f.db.collection::<Document>(WARM_POOL_TARGETS_V2)
        .update_one(doc! {"_id":&target}, doc! {
            "$set":{"mode":mode.as_str(),"status":"active","target_replicas":if cold {0_i64} else {2},
                    "operator_replicas":Bson::Null,"last_detached_at_ms":1_i64,"idle_ttl_ms":ttl},
            "$inc":{"revision":1_i64}
        })
        .await
        .unwrap();
    if missing_revision {
        f.db.collection::<Document>(WARM_POOL_TARGETS_V2)
            .update_one(doc! {"_id":&target}, doc! {"$unset":{"revision":""}})
            .await
            .unwrap();
    }
    let record = f.store.pool_target(&target).await.unwrap().unwrap();
    let observed_revision = record.revision;
    assert!(record.target.op_lease.is_none());
    let lanes = [f.lane().await];
    let reconciler = PoolTargetReconciler::new(
        f.store.clone(),
        f.control.clone(),
        Arc::new(FakeWake::default()),
    );
    *gate.lock().unwrap() = Some(target.clone());
    let worker = tokio::spawn(async move {
        reconciler
            .reconcile(&record, &lanes, MEMBER, now_ms())
            .await
    });
    tokio::time::timeout(Duration::from_secs(30), decision)
        .await
        .unwrap()
        .unwrap();

    let (status, selected) = f.create(2000, "reselect").await;
    assert_eq!(status, axum::http::StatusCode::ACCEPTED, "{selected}");
    assert_eq!(selected["id"], target);
    assert_eq!(selected["disabled_pool"]["id"], prior);
    assert_eq!(
        f.lane().await.active_default_pool_id.as_deref(),
        Some(target.as_str())
    );
    let selected = f.store.pool_target(&target).await.unwrap().unwrap();
    assert_eq!(selected.revision, observed_revision + 1);
    assert_eq!(selected.target.status, WarmPoolStatus::Active);
    assert_eq!(selected.target.target_replicas, 2);
    let collections = [LANE_RELEASES, WARM_POOL_TARGETS_V2, "operation_claims"];
    let mut before = Vec::new();
    for name in collections {
        before.push(f.rows(name).await);
    }
    let scale = || {
        let state = f.control.state();
        (
            state.pools[&target].desired,
            state.reconciles,
            state.retires,
        )
    };
    let provider = scale();
    assert_eq!(provider.0, 2);
    release.send(()).unwrap();
    assert_eq!(worker.await.unwrap().unwrap(), PoolStep::Lost);
    for (name, rows) in collections.into_iter().zip(before) {
        assert_eq!(f.rows(name).await, rows, "{name}");
    }
    assert_eq!(scale(), provider);
    f.db.drop().await.unwrap();
}
