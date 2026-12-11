use std::{collections::VecDeque, sync::Mutex, time::UNIX_EPOCH};

use layer2_core::sandbox::{
    financial_admission::hold::{FundingControl, HoldAction, HoldIntent, HoldResult},
    store::SandboxStore,
};
use mongodb::{
    bson::{doc, Document},
    Client,
};

use super::*;

mod sweep_isolation;
use crate::sandbox::funding::{
    reconcile::StandingReconciler, NoopFundingAdapter, SandboxFundingAdapter,
};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn standing_startup_refuses_unreviewed_enforcement_and_shadow_has_no_admission() {
    let client = Client::with_uri_str(
        std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required"),
    )
    .await
    .unwrap();
    let name = format!("cma_c6_startup_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let mut config = SandboxFinancialConfig {
        producer: crate::config::SandboxBillingConfig {
            base_url: "https://producer.example/api/v1/billing/sandboxes/"
                .parse()
                .unwrap(),
            credential_ref: String::new(),
            client_credentials: Some((
                "SYNTHETIC_PRODUCER_ID".into(),
                "SYNTHETIC_PRODUCER_SECRET".into(),
            )),
            producer_id: "7aba7c3c-28c0-4eb8-ba0e-be8d9429e51b".into(),
        },
        issuer: "https://identity.example".into(),
        checkout_base: "https://identity.example".parse().unwrap(),
        return_url: "https://cma.example/usage?billing_return=1"
            .parse()
            .unwrap(),
        enforce: true,
    };
    let failure = FinancialAuthority::new(config.clone(), store.clone())
        .err()
        .unwrap();
    assert_eq!(
        failure,
        "Sandbox financial enforcement requires approved C6 lifecycle and single-writer readiness"
    );

    config.enforce = false;
    let producer = Arc::new(SyntheticProducer(AtomicUsize::new(0)));
    let shadow = FinancialAuthority::with_client(config, store, |config| {
        StandingClient::with_producer(config, producer)
    })
    .unwrap();
    assert!(shadow.admission().is_none());
    assert_eq!(
        shadow
            .owner_observation(&layer2_core::SubjectId::new("synthetic-owner"), None)
            .await
            .unwrap(),
        None
    );
    client.database(&name).drop().await.unwrap();
}

#[derive(Default)]
struct RecordingControl {
    calls: Mutex<Vec<HoldIntent>>,
    results: Mutex<VecDeque<HoldResult>>,
}

#[async_trait::async_trait]
impl FundingControl for RecordingControl {
    async fn reconcile_financial_hold(&self, intent: HoldIntent) -> HoldResult {
        self.calls.lock().unwrap().push(intent);
        self.results
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected hold delivery")
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c6_reconciler_persists_retry_and_expiry_across_restart() {
    let client = Client::with_uri_str(
        std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required"),
    )
    .await
    .unwrap();
    let name = format!("cma_c6_reconcile_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let mut sandbox = crate::sandbox::funding::tests::sandbox();
    sandbox.revision = 1;
    sandbox.runtime.as_mut().unwrap().provision_generation = Some(1);
    store.create_sandbox(sandbox.clone()).await.unwrap();

    let owner = OwnerRef {
        issuer: "https://identity.example".into(),
        subject: sandbox.owner.to_string(),
        kind: OwnerKind::User,
    };
    let now = crate::sandbox::funding::standing::wall_ms().unwrap();
    let first = standing(&owner, now, now + 20_000);
    let renewed = standing(&owner, now + 1, now + 120_000);
    let replies = Arc::new(Mutex::new(VecDeque::from([first])));
    let (authority, server) = standing_server(&store, &owner, replies.clone()).await;
    let rows = store.sandbox_standing_records();
    let record = doc! {"_id": {"funding_intent_v2": sandbox.id.as_str()}};
    let seen = doc! {"_id": identity(&owner)};
    let time = |ms| UNIX_EPOCH + Duration::from_millis(ms);
    let legacy = Arc::new(NoopFundingAdapter);
    let shadow = StandingReconciler::new(legacy.clone(), authority.clone(), None);
    shadow.renew_due(time(now)).await.unwrap();
    assert!(rows.find_one(record.clone()).await.unwrap().is_none());
    let port = Arc::new(RecordingControl::default());
    *port.results.lock().unwrap() = VecDeque::from([
        HoldResult::Retryable,
        HoldResult::Accepted {
            operation_id: "synthetic-clear-operation".into(),
        },
        HoldResult::Accepted {
            operation_id: "synthetic-expiry-operation".into(),
        },
        HoldResult::AlreadyApplied,
    ]);
    let worker = StandingReconciler::new(legacy.clone(), authority.clone(), Some(port.clone()));
    worker.renew_due(time(now)).await.unwrap();
    assert_eq!(
        rows.find_one(record.clone())
            .await
            .unwrap()
            .unwrap()
            .get_document("delivery")
            .unwrap()
            .get_document("result")
            .unwrap()
            .get_str("result")
            .unwrap(),
        "retryable"
    );
    drop(worker);

    let worker = StandingReconciler::new(legacy, authority, Some(port.clone()));
    worker.renew_due(time(now + 2_000)).await.unwrap();
    let clear = rows.find_one(record.clone()).await.unwrap().unwrap();
    assert_operation(&clear, "synthetic-clear-operation");
    rows.update_one(seen.clone(), doc! {"$set": {"refresh_after_ms": 0_i64}})
        .await
        .unwrap();
    worker.renew_due(time(now + 21_000)).await.unwrap();
    let expired = rows.find_one(record.clone()).await.unwrap().unwrap();
    assert_operation(&expired, "synthetic-expiry-operation");

    replies.lock().unwrap().push_back(renewed);
    rows.update_one(seen, doc! {"$set": {"refresh_after_ms": 0_i64}})
        .await
        .unwrap();
    worker.renew_due(time(now + 21_000)).await.unwrap();
    let calls = port.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 4);
    assert_eq!(calls[0].delivery_key(), calls[1].delivery_key());
    assert_eq!(
        calls[2].identity().unwrap().action,
        HoldAction::ExpireLease(now + 20_000)
    );
    assert_eq!(calls[3].delivery_key(), calls[0].delivery_key());
    assert!(calls[3].valid_until_ms > calls[0].valid_until_ms);
    assert_eq!(store.get_sandbox(&sandbox.id).await.unwrap(), Some(sandbox));
    server.abort();
    client.database(&name).drop().await.unwrap();
}

pub(in crate::sandbox::funding) async fn standing_server(
    store: &Arc<MongoSandboxStore>,
    owner: &OwnerRef,
    replies: Arc<Mutex<VecDeque<Standing>>>,
) -> (Arc<FinancialAuthority>, tokio::task::JoinHandle<()>) {
    standing_server_with_minima(store, owner, replies, Arc::default()).await
}

async fn standing_server_with_minima(
    store: &Arc<MongoSandboxStore>,
    owner: &OwnerRef,
    replies: Arc<Mutex<VecDeque<Standing>>>,
    requested_minima: Arc<Mutex<Vec<Option<String>>>>,
) -> (Arc<FinancialAuthority>, tokio::task::JoinHandle<()>) {
    let route = get(
        move |Query(query): Query<std::collections::HashMap<String, String>>| async move {
            requested_minima
                .lock()
                .unwrap()
                .push(query.get("min_standing_revision").cloned());
            match replies.lock().unwrap().pop_front() {
                Some(value) => ([("cache-control", "no-store")], axum::Json(value)).into_response(),
                None => StatusCode::SERVICE_UNAVAILABLE.into_response(),
            }
        },
    );
    standing_server_for_route(store, owner, route).await
}

async fn standing_server_for_route(
    store: &Arc<MongoSandboxStore>,
    owner: &OwnerRef,
    route: axum::routing::MethodRouter,
) -> (Arc<FinancialAuthority>, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/", listener.local_addr().unwrap())
        .parse()
        .unwrap();
    let app = Router::new().route("/account-standing", route);
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let authority = FinancialAuthority::with_client(
        SandboxFinancialConfig {
            producer: crate::config::SandboxBillingConfig {
                base_url,
                credential_ref: String::new(),
                client_credentials: None,
                producer_id: "synthetic-producer".into(),
            },
            issuer: owner.issuer.clone(),
            checkout_base: "https://identity.example".parse().unwrap(),
            return_url: "https://cma.example/usage?billing_return=1"
                .parse()
                .unwrap(),
            enforce: false,
        },
        store.clone(),
        |config| {
            StandingClient::with_producer(config, Arc::new(SyntheticProducer(AtomicUsize::new(0))))
        },
    )
    .unwrap();
    (authority, server)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c6_reconciles_recent_authority_across_pages_and_workers() {
    use crate::sandbox::funding::standing_wire::{Action, Reason};
    use std::collections::BTreeSet;

    let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let name = format!("cma_c6_pages_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let mut sandbox = crate::sandbox::funding::tests::sandbox();
    sandbox.revision = 1;
    sandbox.runtime.as_mut().unwrap().provision_generation = Some(1);
    let mut ids = BTreeSet::new();
    for index in 0..65 {
        sandbox.id = layer2_core::SandboxId(format!("sbx_{index:032x}"));
        sandbox.name = format!("synthetic-{index}");
        sandbox.lifecycle.home = None;
        store.create_sandbox(sandbox.clone()).await.unwrap();
        ids.insert(sandbox.id.clone());
    }

    let owner = OwnerRef {
        issuer: "https://identity.example".into(),
        subject: sandbox.owner.to_string(),
        kind: OwnerKind::User,
    };
    let replies = Arc::new(Mutex::new(VecDeque::new()));
    let (authority, server) = standing_server(&store, &owner, replies.clone()).await;
    let port = Arc::new(RecordingControl::default());
    let new_worker = || {
        StandingReconciler::new(
            Arc::new(NoopFundingAdapter),
            authority.clone(),
            Some(port.clone()),
        )
    };
    let worker = new_worker();
    let second = new_worker();

    let start = crate::sandbox::funding::standing::wall_ms().unwrap();
    for (offset, revision, hold_action, worker) in [
        (0, 41, HoldAction::Restrict, &worker),
        (1, 42, HoldAction::Clear, &worker),
        (2, 42, HoldAction::Clear, &second),
    ] {
        let observed = crate::sandbox::funding::standing::wall_ms()
            .unwrap()
            .max(start + offset);
        let mut body = standing(&owner, observed, observed + 90_000 + offset);
        body.standing_revision = Decimal(revision);
        if hold_action == HoldAction::Restrict {
            body.funding_state = FundingState::Restricted;
            body.reason_code = Reason::BufferExceeded;
            body.allowed_actions = vec![
                Action::ReadHistory,
                Action::DownloadFiles,
                Action::DeleteSandbox,
                Action::TopUp,
            ];
        }
        port.results
            .lock()
            .unwrap()
            .extend(std::iter::repeat_n(HoldResult::AlreadyApplied, 65));
        for (page, expected_deliveries) in [64, 65].into_iter().enumerate() {
            replies.lock().unwrap().push_back(body.clone());
            authority.refresh(&owner, None).await.unwrap();
            let tick = UNIX_EPOCH + Duration::from_millis(observed);
            assert_eq!(
                worker.renew_due(tick).await.unwrap(),
                0,
                "page {page} must reuse the recent read"
            );
            assert_eq!(port.calls.lock().unwrap().len(), expected_deliveries);
        }
        let calls = std::mem::take(&mut *port.calls.lock().unwrap());
        assert_eq!(calls.len(), ids.len());
        assert_eq!(
            calls
                .iter()
                .map(|intent| intent.sandbox_id.clone())
                .collect::<BTreeSet<_>>(),
            ids
        );
        assert!(calls
            .iter()
            .all(|intent| intent.identity().unwrap().action == hold_action
                && intent.standing_revision == revision
                && intent.valid_until_ms == body.valid_until_ms.0));
    }
    server.abort();
    client.database(&name).drop().await.unwrap();
}

fn assert_operation(row: &Document, operation_id: &str) {
    let receipt = row
        .get_document("delivery")
        .unwrap()
        .get_document("result")
        .unwrap();
    assert_eq!(receipt.get_str("operation_id").unwrap(), operation_id);
}

pub(in crate::sandbox::funding) fn standing(
    owner: &OwnerRef,
    observed: u64,
    expires: u64,
) -> Standing {
    serde_json::from_value(json!({
        "schema_version": 1, "owner_ref": owner, "account_ref": "synthetic-account",
        "service_id": SERVICE_ID, "standing_revision": "42", "policy_version": "synthetic-policy",
        "funding_state": "normal", "reason_code": "ok", "usage_watermark": "synthetic-watermark",
        "observed_at_ms": observed.to_string(), "valid_until_ms": expires.to_string(),
        "allowed_actions": ["create_sandbox", "resume_sandbox", "new_conversation", "continue_compute",
            "read_history", "download_files", "delete_sandbox", "top_up"],
        "top_up_url": "https://identity.example/billing/top-up?return_to=https%3A%2F%2Fcma.example%2Fusage%3Fbilling_return%3D1"
    })).unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn standing_reload_uses_durable_minimum_and_fails_closed_on_a_corrupt_row() {
    let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let name = format!("cma_standing_reload_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let owner = OwnerRef {
        issuer: "https://identity.example".into(),
        subject: "synthetic-reload-owner".into(),
        kind: OwnerKind::User,
    };
    let now = crate::sandbox::funding::standing::wall_ms().unwrap();
    let original = standing(&owner, now, now + 30_000);
    let mut older = original.clone();
    older.standing_revision = Decimal(41);
    let replies = Arc::new(Mutex::new(VecDeque::from([original.clone()])));
    let (authority, server) = standing_server(&store, &owner, replies.clone()).await;
    authority.refresh(&owner, None).await.unwrap();
    server.abort();
    drop(authority);

    let reopened_store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let requested_minima = Arc::new(Mutex::new(Vec::new()));
    let mut higher = original.clone();
    higher.standing_revision = Decimal(43);
    replies
        .lock()
        .unwrap()
        .extend([older, original.clone(), higher.clone()]);
    let (reopened, server) = standing_server_with_minima(
        &reopened_store,
        &owner,
        replies.clone(),
        requested_minima.clone(),
    )
    .await;
    assert_eq!(
        reopened.refresh(&owner, None).await.unwrap_err(),
        StandingError::RevisionUnavailable
    );
    assert_eq!(
        reopened.refresh(&owner, None).await.unwrap().standing,
        original
    );
    assert_eq!(
        reopened
            .refresh(&owner, Some(Decimal(43)))
            .await
            .unwrap()
            .standing,
        higher
    );
    assert_eq!(
        *requested_minima.lock().unwrap(),
        [Some("42".into()), Some("42".into()), Some("43".into())]
    );

    let rows = reopened_store.sandbox_standing_records();
    let filter = doc! { "_id": identity(&owner) };
    replies.lock().unwrap().push_back(higher);
    rows.update_one(
        filter.clone(),
        doc! { "$set": { "document_schema_version": 97_i64 } },
    )
    .await
    .unwrap();
    assert_eq!(
        reopened.refresh(&owner, None).await.unwrap_err(),
        StandingError::Invalid
    );
    assert_eq!(
        replies.lock().unwrap().len(),
        1,
        "unsupported local schema must fail before the read"
    );
    rows.update_one(
        filter.clone(),
        doc! { "$set": { "document_schema_version": "invalid" } },
    )
    .await
    .unwrap();
    assert_eq!(
        reopened.refresh(&owner, None).await.unwrap_err(),
        StandingError::Unavailable
    );
    assert_eq!(
        replies.lock().unwrap().len(),
        1,
        "corrupt local authority must fail before the read"
    );
    assert_eq!(
        rows.find_one(filter)
            .await
            .unwrap()
            .unwrap()
            .get_str("document_schema_version")
            .unwrap(),
        "invalid"
    );
    server.abort();
    client.database(&name).drop().await.unwrap();
}
