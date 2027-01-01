use super::*;
use crate::agent_manager::shard_router::{DispatchFixture, DispatchRouting};
use crate::config::SandboxBillingConfig;
use crate::outbox::home::tests::settle_claimed_home;
use crate::sandbox::funding::{
    self, FundingRenewalWorker, FundingWindow, RetainedWindow, SandboxBillingState,
};
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
};
use crate::sandbox::worker_tests::native_suspension_tests::RecordingRetirementProvider;
use crate::store::outbox_debts::{ClaimOutcome, WriteDisposition};
use crate::store::MongoSandboxStore;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::post,
    Json, Router,
};
use layer2_core::sandbox_usage::Allocation;
use layer2_core::{sandbox_shard_id, CompensationDebtKind, OutboxStatus};
use mongodb::bson::{doc, DateTime, Document};
use serde_json::{json, Value};

struct StoreFault {
    store: Arc<MongoSandboxStore>,
    admin: mongodb::Database,
    billing_app: String,
    sandbox_id: SandboxId,
    requests: Mutex<Vec<(String, Value)>>,
    accepted: Mutex<Option<(String, Value)>>,
    first_frozen_window: Mutex<Option<RetainedWindow>>,
    fault_entry_count: Mutex<Option<i64>>,
    admissions: AtomicUsize,
}

async fn reject_funding_admission(State(fixture): State<Arc<StoreFault>>) -> StatusCode {
    fixture.admissions.fetch_add(1, Ordering::SeqCst);
    StatusCode::CONFLICT
}

async fn settle(
    State(fixture): State<Arc<StoreFault>>,
    Path(window): Path<String>,
    Json(request): Json<Value>,
) -> Json<Value> {
    let attempt = (window.clone(), request.clone());
    let first = {
        let mut accepted = fixture.accepted.lock().unwrap();
        if let Some(original) = accepted.as_ref() {
            assert_eq!(&attempt, original);
            false
        } else {
            *accepted = Some(attempt.clone());
            true
        }
    };
    fixture.requests.lock().unwrap().push(attempt);
    if first {
        let frozen = fixture
            .store
            .sandbox_billing_state(&fixture.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(frozen.evidence_cursor, 0);
        assert_eq!(frozen.windows.len(), 1);
        assert_eq!(frozen.windows[0].window.window_id, window);
        assert!(frozen.windows[0].evidence.is_some());
        *fixture.first_frozen_window.lock().unwrap() = Some(frozen.windows[0].clone());
        let configured = fixture
            .admin
            .run_command(doc! {
                "configureFailPoint": "failCommand",
                "mode": {"times": 1},
                "data": {
                    "failCommands": ["update"],
                    "appName": &fixture.billing_app,
                    "errorCode": 2,
                },
            })
            .await
            .unwrap();
        *fixture.fault_entry_count.lock().unwrap() = Some(failpoint_count(&configured));
    }
    Json(json!({
        "evidence_accepted": true,
        "window_id": window,
        "owner_id": request["owner_id"],
        "sandbox_id": request["sandbox_id"],
        "runtime_generation": request["runtime_generation"],
    }))
}

fn failpoint_count(reply: &Document) -> i64 {
    reply
        .get_i64("count")
        .unwrap_or_else(|_| i64::from(reply.get_i32("count").unwrap()))
}

fn adapter(
    address: std::net::SocketAddr,
    store: Arc<MongoSandboxStore>,
    provider: &RecordingRetirementProvider,
) -> Arc<dyn SandboxFundingAdapter> {
    funding::production(
        Some(SandboxBillingConfig {
            base_url: format!("http://{address}/api/v1/billing/sandboxes/")
                .parse()
                .unwrap(),
            credential_ref: "USER".into(),
            client_credentials: None,
            producer_id: "fixture-funding-producer".into(),
        }),
        store,
        provider.adapter(),
        "test".into(),
    )
    .unwrap()
}

async fn seed_window(store: &MongoSandboxStore, parent: &Sandbox) -> FundingWindow {
    let from = seconds_from_rfc3339(&parent.created_at).unwrap();
    let until = from + 60;
    store
        .append_sandbox_event(
            &parent.id,
            parent.created_at.clone(),
            SandboxEventKind::Created,
        )
        .await
        .unwrap();
    store
        .checkpoint_usage_observed(
            parent.id.as_str(),
            &rfc3339_at(SystemTime::UNIX_EPOCH + Duration::from_secs(until)),
            true,
        )
        .await
        .unwrap();
    let generation = parent
        .runtime
        .as_ref()
        .unwrap()
        .provision_generation
        .unwrap();
    let mut state = SandboxBillingState::new(parent, generation);
    let window = FundingWindow {
        request_id: "fixture-final-request".into(),
        quote_id: "fixture-final-quote".into(),
        window_id: "fixture-final-window".into(),
        owner_id: parent.owner.to_string(),
        sandbox_id: parent.id.to_string(),
        runtime_generation: generation,
        allocation: Allocation::from_sandbox(parent),
        covered_from: from,
        covered_until: until,
        receipt: json!({"fixture": "completed-window"}),
    };
    state.windows.push(RetainedWindow {
        window: window.clone(),
        evidence: None,
    });
    state.current = Some(window.clone());
    state.coverage_start = from;
    state.stopped = true;
    store.save_sandbox_billing_state(&mut state).await.unwrap();
    window
}

pub(super) async fn exercise(with_window: bool) {
    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let store = Arc::new(store);
    let seeded = store
        .seed_native_retirement_fixture("sbx_funding_retirement")
        .await;
    let mut active = store
        .get_sandbox(&seeded.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let provider = RecordingRetirementProvider::new(&mut active).await;
    let offered_revision = active.revision;
    active.revision += 1;
    store
        .save_sandbox(offered_revision, active.clone())
        .await
        .unwrap();
    let capacity = store.owner_capacity(&active.owner).await.unwrap();
    assert_eq!(capacity.counts, [(SandboxStatus::Active, 1)]);
    assert_eq!(capacity.retiring_released, 0);
    assert!(store
        .sandbox_billing_state(&active.id)
        .await
        .unwrap()
        .is_none());
    let window = if with_window {
        Some(seed_window(&store, &active).await)
    } else {
        None
    };
    let billing_app = format!("k1-funding-{}", database.name());
    let billing_store = if with_window {
        let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
            .expect("disposable replica set with test commands");
        let mut options = mongodb::options::ClientOptions::parse(uri).await.unwrap();
        options.app_name = Some(billing_app.clone());
        let billing_client = mongodb::Client::with_options(options).unwrap();
        Arc::new(
            MongoSandboxStore::open(&billing_client, database.name())
                .await
                .unwrap(),
        )
    } else {
        store.clone()
    };

    let evidence = Arc::new(StoreFault {
        store: store.clone(),
        admin: database.client().database("admin"),
        billing_app,
        sandbox_id: active.id.clone(),
        requests: Mutex::new(Vec::new()),
        accepted: Mutex::new(None),
        first_frozen_window: Mutex::new(None),
        fault_entry_count: Mutex::new(None),
        admissions: AtomicUsize::new(0),
    });
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    let app = Router::new()
        .route(
            "/api/v1/billing/sandboxes/windows/{window}/evidence",
            post(settle),
        )
        .route(
            "/api/v1/billing/sandboxes/quotes",
            post(reject_funding_admission),
        )
        .route(
            "/api/v1/billing/sandboxes/windows",
            post(reject_funding_admission),
        )
        .with_state(evidence.clone());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let funding = adapter(address, billing_store, &provider);
    let request = RetireRequest {
        sandbox_id: &active.id,
        owner: &active.owner,
        op_id: "fixture-funding-retirement",
        member: "fixture-retire-worker",
        now_ms: DateTime::now().timestamp_millis(),
    };
    let RetirementOutcome::Sealed(receipt) = store.seal_retirement(&request).await.unwrap() else {
        panic!("expected one numbered retirement seal");
    };
    let sealed = database
        .collection::<Document>("sandboxes")
        .find_one(doc! {"_id": active.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(sealed.get_bool("owner_slot_released").unwrap());
    let capacity = store.owner_capacity(&active.owner).await.unwrap();
    assert!(capacity.counts.is_empty());
    assert_eq!(capacity.retiring_released, 1);
    let now_ms = DateTime::now().timestamp_millis();
    let target = RetireTarget {
        sandbox_id: &active.id,
        owner: &active.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    let retention = Duration::from_secs(60);
    assert_eq!(
        store
            .publish_retirement(&target, now_ms, retention)
            .await
            .unwrap(),
        RetirementPublication::Pending,
    );
    let outbox = store.outbox_debts();
    let due = outbox
        .due_in(&[sandbox_shard_id(active.id.as_str())], now_ms, 2)
        .await
        .unwrap();
    let [home] = due.as_slice() else {
        panic!("expected one exact Home debt")
    };
    assert_eq!(home.kind, CompensationDebtKind::HomeStorageRelease);
    let ClaimOutcome::Claimed(claim) = outbox
        .claim_in(home, "fixture-home-worker", now_ms, now_ms + 60_000)
        .await
        .unwrap()
    else {
        panic!("expected custody of the exact Home debt")
    };
    let result = settle_claimed_home(&provider.home_release(home), home, &claim, &|| true)
        .await
        .unwrap();
    assert_eq!(
        outbox.finish_claim(&claim, result, now_ms).await.unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled),
    );
    assert!(provider.original_resources_absent());
    let teardown_count = provider.delete_count();
    assert!(teardown_count > 0);

    let now = SystemTime::now();
    let completed = funding.renew_due(now).await.unwrap();
    if with_window {
        let configured_count = evidence.fault_entry_count.lock().unwrap().unwrap();
        let disabled = evidence
            .admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
        assert_eq!(failpoint_count(&disabled), configured_count + 1);
    } else {
        assert_eq!(completed, 0);
    }
    let before = store.sandbox_billing_state(&active.id).await.unwrap();
    if let Some(before) = &before {
        assert_eq!(before.evidence_cursor, 0);
        assert_eq!(before.windows.len(), 1);
        assert_eq!(Some(&before.windows[0].window), window.as_ref());
        assert_eq!(
            Some(&before.windows[0]),
            evidence.first_frozen_window.lock().unwrap().as_ref(),
        );
        assert_eq!(evidence.requests.lock().unwrap().len(), 1);
    } else {
        assert!(window.is_none());
        assert!(evidence.requests.lock().unwrap().is_empty());
    }
    assert_eq!(
        store.get_sandbox(&active.id).await.unwrap().unwrap().status,
        SandboxStatus::Retiring
    );

    let harness = Harness::new(Vec::new(), 0, retention).await;
    let worker = SandboxWorker::new_with_funding(
        harness.worker_dependencies(
            store.clone(),
            provider.adapter(),
            harness.credentials.clone(),
        ),
        SandboxWorkerConfig::new(
            "fixture-retire-worker",
            "test",
            runtime_image(),
            harness.policy.clone(),
        ),
        funding,
    );
    worker.install_sealed_retirements(store.clone()).unwrap();
    let routing = DispatchRouting::fixture();
    assert_eq!(
        worker
            .run_due_in(SystemTime::now(), &routing)
            .await
            .unwrap(),
        1
    );

    let reopened = Arc::new(
        MongoSandboxStore::open(database.client(), database.name())
            .await
            .unwrap(),
    );
    let retired = reopened.get_sandbox(&active.id).await.unwrap().unwrap();
    assert_eq!(retired.status, SandboxStatus::Retired);
    assert!(retired.runtime.is_none());
    assert!(retired.lifecycle.home.as_ref().unwrap().released);
    assert_eq!(
        reopened.seal_retirement(&request).await.unwrap(),
        RetirementOutcome::Retired {
            receipt,
            purge_after: retired.purge_after.unwrap()
        },
    );
    let owner = database
        .collection::<Document>("sandbox_admissions")
        .find_one(doc! {"_id": active.owner.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(owner.get_i64("fence").unwrap(), 1);

    assert!(provider.original_resources_absent());
    let restarted = adapter(address, reopened.clone(), &provider);
    if let Some(before) = &before {
        let due = SystemTime::UNIX_EPOCH + Duration::from_secs(before.retry_at);
        if let Ok(delay) = due.duration_since(SystemTime::now()) {
            tokio::time::sleep(delay).await;
        }
        let (stop, stopped) = tokio::sync::watch::channel(false);
        let sweep = FundingRenewalWorker::new(restarted.clone()).spawn(stopped);
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let state = reopened
                    .sandbox_billing_state(&active.id)
                    .await
                    .unwrap()
                    .unwrap();
                if state.windows.is_empty() && state.revision > before.revision + 1 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the fresh funding worker must acknowledge the original window");
        stop.send(true).unwrap();
        sweep.await.unwrap();
    }
    assert_eq!(provider.delete_count(), teardown_count);
    let durable = reopened.sandbox_billing_state(&active.id).await.unwrap();
    if let Some(before) = before {
        let settled = durable.unwrap();
        let frozen = before.windows[0].evidence.as_ref().unwrap();
        let cutoff = before.windows[0].window.covered_until;
        let last = frozen
            .intervals
            .iter()
            .rev()
            .find(|interval| interval.ended_at <= cutoff)
            .unwrap();
        assert!(settled.windows.is_empty());
        assert_eq!(settled.evidence_cursor, last.revision);
        assert_eq!(settled.revision, before.revision + 2);
        let requests = evidence.requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0], requests[1]);
        assert_eq!(
            evidence.accepted.lock().unwrap().as_ref(),
            Some(&requests[0])
        );
    } else {
        assert!(durable.is_none());
        assert!(evidence.requests.lock().unwrap().is_empty());
    }
    assert_eq!(restarted.renew_due(SystemTime::now()).await.unwrap(), 0);
    assert_eq!(evidence.admissions.load(Ordering::SeqCst), 0);
    server.abort();
    database.drop().await.unwrap();
}
