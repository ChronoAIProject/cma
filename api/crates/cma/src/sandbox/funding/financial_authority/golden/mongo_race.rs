use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use mongodb::{
    bson::doc, event::command::CommandEvent, event::EventHandler, options::ClientOptions, Client,
};
use tokio::sync::Notify;

use super::{
    super::{identity, FinancialAuthority},
    reconciler::standing_server,
};
use crate::{
    sandbox::funding::{
        standing::wall_ms,
        standing_wire::{
            Action, Decimal, FundingState, Observation, OwnerKind, OwnerRef, Reason, Standing,
            StandingError, SERVICE_ID,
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
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if matches!(event, CommandEvent::Started(event) if event.command_name == command)
            && events.armed.swap(false, Ordering::SeqCst)
        {
            // The driver's async event callback runs in a separate task. Only
            // the synchronous callback can stop the write before it is sent.
            tokio::task::block_in_place(|| {
                events.entered.notify_one();
                tokio::runtime::Handle::current().block_on(async {
                    tokio::time::timeout(Duration::from_secs(10), events.release.notified())
                        .await
                        .expect("newer Mongo writer must finish before releasing the older write");
                });
            });
        }
    }));
    Client::with_options(options).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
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
    let (authority, server) = standing_server(&store, &owner, replies).await;
    authority.refresh_within_budget(&owner, None).await.unwrap();
    let (older_result, newer_result) = race_writes(authority.clone(), &owner, &gate).await;
    server.abort();
    let retained = authority
        .records
        .find_one(doc! {"_id": identity(&owner)})
        .await;
    mongo.database(&name).drop().await.unwrap();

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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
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
    let (authority, server) = standing_server(&store, &owner, replies).await;
    let (older_result, newer_result) = race_writes(authority.clone(), &owner, &gate).await;
    server.abort();
    let retained = authority
        .records
        .find_one(doc! { "_id": identity(&owner) })
        .await;
    client.database(&name).drop().await.unwrap();

    assert_eq!(newer_result.unwrap().standing, newer);
    assert_eq!(
        older_result.unwrap_err(),
        StandingError::RevisionUnavailable
    );
    let retained = retained.unwrap().unwrap();
    assert_eq!(retained.observed_at_ms, newer.observed_at_ms);
    assert_eq!(retained.valid_until_ms, newer.valid_until_ms);
}

async fn race_writes(
    authority: Arc<FinancialAuthority>,
    owner: &OwnerRef,
    gate: &UpdateGate,
) -> (
    Result<Observation, StandingError>,
    Result<Observation, StandingError>,
) {
    gate.armed.store(true, Ordering::SeqCst);
    let older_writer = authority.clone();
    let older_owner = owner.clone();
    let older =
        tokio::spawn(async move { older_writer.refresh_within_budget(&older_owner, None).await });
    // The older write has already captured its replacement predicate or
    // observed a missing row. Publish the newer lease before it reaches Mongo.
    tokio::time::timeout(Duration::from_secs(10), gate.entered.notified())
        .await
        .expect("older Mongo writer must reach the command barrier");
    let newer = authority.refresh(owner, None).await;
    gate.release.notify_one();
    let older = tokio::time::timeout(Duration::from_secs(10), older)
        .await
        .expect("older Mongo writer must finish after release")
        .expect("older Mongo writer must not panic");
    (older, newer)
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
