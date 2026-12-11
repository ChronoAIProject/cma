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
    let replies = Arc::new(Mutex::new(VecDeque::from([first.clone(), first.clone()])));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/", listener.local_addr().unwrap())
        .parse()
        .unwrap();
    let serve = replies.clone();
    let app = Router::new().route(
        "/account-standing",
        get(move || async move {
            let reply = serve.lock().unwrap().pop_front();
            match reply {
                Some(value) => ([("cache-control", "no-store")], axum::Json(value)).into_response(),
                None => StatusCode::SERVICE_UNAVAILABLE.into_response(),
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let authority = Arc::new(FinancialAuthority {
        client: StandingClient::with_producer(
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
            Arc::new(SyntheticProducer(AtomicUsize::new(0))),
        )
        .unwrap(),
        records: store.sandbox_standing_records().clone_with_type(),
        store: store.clone(),
        issuer: owner.issuer.clone(),
        enforcement: false,
    });
    let rows = store.sandbox_standing_records();
    let record = doc! {"_id": {"funding_intent_v2": sandbox.id.as_str()}};
    let seen = doc! {"_id": identity(&owner)};
    let time = |ms| UNIX_EPOCH + Duration::from_millis(ms);
    let legacy = Arc::new(NoopFundingAdapter);
    let shadow = StandingReconciler::new(legacy.clone(), authority.clone(), None);
    shadow.renew_due(time(now)).await.unwrap();
    assert!(rows.find_one(record.clone()).await.unwrap().is_none());
    rows.update_one(seen.clone(), doc! {"$set": {"refresh_after_ms": 0_i64}})
        .await
        .unwrap();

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

fn assert_operation(row: &Document, operation_id: &str) {
    let receipt = row
        .get_document("delivery")
        .unwrap()
        .get_document("result")
        .unwrap();
    assert_eq!(receipt.get_str("operation_id").unwrap(), operation_id);
}

pub(super) fn standing(owner: &OwnerRef, observed: u64, expires: u64) -> Standing {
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
