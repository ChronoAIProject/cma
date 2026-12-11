use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use axum::{http::StatusCode, response::IntoResponse, routing::get, Router};
use mongodb::{
    bson::doc, event::command::CommandEvent, event::EventHandler, options::ClientOptions, Client,
};
use tokio::sync::Notify;

use super::super::{identity, FinancialAuthority};
use super::SyntheticProducer;
use crate::{
    config::{SandboxBillingConfig, SandboxFinancialConfig},
    sandbox::funding::{
        standing::{wall_ms, StandingClient},
        standing_wire::{
            Action, Decimal, FundingState, OwnerKind, OwnerRef, Reason, Standing, StandingError,
            SERVICE_ID,
        },
    },
    store::MongoSandboxStore,
};

#[derive(Default)]
struct UpdateGate {
    armed: AtomicBool,
    entered: Notify,
    release: Notify,
}

async fn gated_client(gate: Arc<UpdateGate>, command: &'static str) -> Client {
    let mut options = ClientOptions::parse(
        std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required"),
    )
    .await
    .unwrap();
    let events = gate.clone();
    options.command_event_handler = Some(EventHandler::async_callback(move |event| {
        let hold = matches!(event, CommandEvent::Started(event) if event.command_name == command)
            && events.armed.swap(false, Ordering::SeqCst);
        let events = events.clone();
        Box::pin(async move {
            if hold {
                events.entered.notify_one();
                events.release.notified().await;
            }
        })
    }));
    Client::with_options(options).unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn standing_mongo_cas_preserves_newer_same_revision_lease() {
    let gate = Arc::new(UpdateGate::default());
    let mongo = gated_client(gate.clone(), "update").await;
    let name = format!("cma_standing_race_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&mongo, &name).await.unwrap());
    let owner = OwnerRef {
        issuer: "https://identity.example".into(),
        subject: "synthetic-owner".into(),
        kind: OwnerKind::User,
    };
    let now = wall_ms().unwrap();
    let initial = standing(&owner, now - 3_000);
    let older = standing(&owner, now - 2_000);
    let newer = standing(&owner, now - 1_000);
    let replies = Arc::new(Mutex::new(VecDeque::from([initial, older, newer.clone()])));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/", listener.local_addr().unwrap())
        .parse()
        .unwrap();
    let app = Router::new().route(
        "/account-standing",
        get(move || async move {
            let reply = replies.lock().unwrap().pop_front();
            match reply {
                Some(value) => ([("cache-control", "no-store")], axum::Json(value)).into_response(),
                None => StatusCode::SERVICE_UNAVAILABLE.into_response(),
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let authority = FinancialAuthority {
        client: StandingClient::with_producer(
            SandboxFinancialConfig {
                producer: SandboxBillingConfig {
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
        store,
        issuer: owner.issuer.clone(),
        enforcement: false,
    };
    let race = tokio::time::timeout(Duration::from_secs(10), async {
        authority.refresh_within_budget(&owner, None).await?;
        gate.armed.store(true, Ordering::SeqCst);
        let (older_result, newer_result) =
            tokio::join!(authority.refresh_within_budget(&owner, None), async {
                // The driver has built A's replacement from the initial row.
                gate.entered.notified().await;
                let newer_result = authority.refresh_within_budget(&owner, None).await;
                gate.release.notify_one();
                newer_result
            },);
        Ok::<_, StandingError>((older_result, newer_result))
    })
    .await;
    server.abort();
    let retained = authority
        .records
        .find_one(doc! {"_id": identity(&owner)})
        .await;
    mongo.database(&name).drop().await.unwrap();

    let (older_result, newer_result) = race
        .expect("writers must reach the update barrier and finish")
        .expect("initial standing must persist");
    assert_eq!(newer_result.unwrap().standing, newer);
    assert_eq!(
        older_result.unwrap_err(),
        StandingError::RevisionUnavailable,
        "the delayed writer must reread and reject its older observation"
    );
    let retained = retained.unwrap().unwrap();
    assert_eq!(retained.standing_revision, newer.standing_revision);
    assert_eq!(retained.observed_at_ms, newer.observed_at_ms);
    assert_eq!(retained.valid_until_ms, newer.valid_until_ms);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn standing_mongo_first_insert_race_preserves_newer_authority() {
    let gate = Arc::new(UpdateGate::default());
    let client = gated_client(gate.clone(), "insert").await;
    let name = format!("cma_standing_insert_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let owner = OwnerRef {
        issuer: "https://identity.example".into(),
        subject: "synthetic-first-writer".into(),
        kind: OwnerKind::User,
    };
    let now = wall_ms().unwrap();
    let older = standing(&owner, now - 2_000);
    let newer = standing(&owner, now - 1_000);
    let replies = Arc::new(Mutex::new(VecDeque::from([older, newer.clone()])));
    let (authority, server) = super::reconciler::standing_server(&store, &owner, replies).await;

    gate.armed.store(true, Ordering::SeqCst);
    let race = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(authority.refresh_within_budget(&owner, None), async {
            // Both writers must observe an empty row before the older insert is sent.
            gate.entered.notified().await;
            let result = authority.refresh_within_budget(&owner, None).await;
            gate.release.notify_one();
            result
        })
    })
    .await;
    server.abort();
    let retained = authority
        .records
        .find_one(doc! { "_id": identity(&owner) })
        .await;
    client.database(&name).drop().await.unwrap();

    let (older_result, newer_result) = race.expect("first inserts must reach the barrier");
    assert_eq!(newer_result.unwrap().standing, newer);
    assert_eq!(
        older_result.unwrap_err(),
        StandingError::RevisionUnavailable
    );
    let retained = retained.unwrap().unwrap();
    assert_eq!(retained.observed_at_ms, newer.observed_at_ms);
    assert_eq!(retained.valid_until_ms, newer.valid_until_ms);
}

fn standing(owner: &OwnerRef, observed_ms: u64) -> Standing {
    Standing {
        schema_version: 1,
        owner_ref: owner.clone(),
        account_ref: "synthetic-account".into(),
        service_id: SERVICE_ID.into(),
        standing_revision: Decimal(42),
        policy_version: "synthetic-policy".into(),
        funding_state: FundingState::Restricted,
        reason_code: Reason::BufferExceeded,
        observed_at_ms: Decimal(observed_ms),
        valid_until_ms: Decimal(observed_ms + 60_000),
        allowed_actions: vec![
            Action::ReadHistory,
            Action::DownloadFiles,
            Action::DeleteSandbox,
            Action::TopUp,
        ],
        usage_watermark: "synthetic-watermark".into(),
        top_up_url: concat!(
            "https://identity.example/billing/top-up?",
            "return_to=https%3A%2F%2Fcma.example%2Fusage%3Fbilling_return%3D1"
        )
        .into(),
    }
}
