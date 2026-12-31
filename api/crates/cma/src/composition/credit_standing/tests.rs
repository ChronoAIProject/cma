use super::*;
use crate::producer_token::{ProducerToken, ProducerTokenError};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use cma_core_store::credit_standing::CreditStopAction;
use cma_usage::credit_standing::{CreditState, CREDIT_STANDING_COLLECTION};
use mongodb::{error::TRANSIENT_TRANSACTION_ERROR, options::ReadConcern, Client};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Mutex,
};
use tokio::sync::oneshot;

const PAYER: &str = "fixture-payer";
const ISSUER: &str = "https://identity.example";
const SERVICE: &str = "fixture-sandbox-service";
const BEARER: &str = "fixture-producer";

struct FixtureToken;

#[async_trait]
impl ProducerTokenProvider for FixtureToken {
    async fn token(&self) -> std::result::Result<ProducerToken, ProducerTokenError> {
        Ok(ProducerToken::new(BEARER.into()))
    }
}

struct StandingPeer {
    reply: Mutex<(StatusCode, Value)>,
    reads: AtomicUsize,
    held_read: Mutex<Option<HeldStandingRead>>,
}

struct HeldStandingRead {
    entered: oneshot::Sender<()>,
    release: oneshot::Receiver<()>,
}

impl StandingPeer {
    fn respond(&self, status: StatusCode, body: Value) {
        *self.reply.lock().unwrap() = (status, body);
    }
}

async fn standing_response(
    State(peer): State<Arc<StandingPeer>>,
    Path(payer): Path<String>,
    headers: HeaderMap,
) -> Response {
    assert_eq!(payer, PAYER);
    assert_eq!(
        headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok()),
        Some("Bearer fixture-producer")
    );
    peer.reads.fetch_add(1, Ordering::Relaxed);
    let (status, body) = peer.reply.lock().unwrap().clone();
    let held = peer.held_read.lock().unwrap().take();
    if let Some(held) = held {
        held.entered
            .send(())
            .expect("fixture awaits the provider read");
        held.release
            .await
            .expect("fixture releases the provider reply");
    }
    (status, Json(body)).into_response()
}

fn answer(revision: u64, state: &str, reason: &str) -> Value {
    let observed = clock().unwrap() - 100;
    json!({
        "schema_version": 1,
        "owner_ref": {"issuer": ISSUER, "kind": "user", "subject": PAYER},
        "service_id": SERVICE,
        "funding_state": state,
        "reason_code": reason,
        "standing_revision": revision.to_string(),
        "restricted_since_revision": (state == "restricted").then(|| revision.to_string()),
        "observed_at_ms": observed.to_string(),
        "valid_until_ms": (observed + 60_000).to_string(),
        "low": state == "restricted",
    })
}

struct Fixture {
    standing: CreditStanding,
    replica: CreditStanding,
    peer: Arc<StandingPeer>,
    server: tokio::task::JoinHandle<()>,
}

impl Fixture {
    async fn start() -> Self {
        Self::with_exhaustion_notices(false).await
    }

    async fn with_exhaustion_notices(enabled: bool) -> Self {
        Self::with_standing_identity(enabled, ISSUER, SERVICE).await
    }

    async fn with_standing_identity(enabled: bool, issuer: &str, service_id: &str) -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB replica set");
        let writer = Client::with_uri_str(&uri).await.unwrap();
        let reader = Client::with_uri_str(&uri).await.unwrap();
        let name = format!("credit_composition_{}", uuid::Uuid::new_v4().simple());
        let database = writer.database(&name);
        crate::store::account_deletions::MongoAccountDeletionStore::open(&database)
            .await
            .unwrap();
        database
            .create_collection(CREDIT_STANDING_COLLECTION)
            .await
            .unwrap();

        if enabled {
            database
                .create_collection(cma_notifications::rules::notification_schema().items)
                .await
                .unwrap();
        }

        let peer = Arc::new(StandingPeer {
            reply: Mutex::new((StatusCode::SERVICE_UNAVAILABLE, Value::Null)),
            reads: AtomicUsize::new(0),
            held_read: Mutex::new(None),
        });
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let base = reqwest::Url::parse(&format!(
            "http://{}/api/v1/billing/sandboxes/",
            listener.local_addr().unwrap()
        ))
        .unwrap();
        let router = Router::new()
            .route(
                "/api/v1/billing/sandboxes/standing/{payer}",
                get(standing_response),
            )
            .with_state(peer.clone());
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let client = |database: Database| CreditStanding {
            exhaustion_notices: enabled.then(|| AutomaticNotifications::new(&database)),
            issuer: issuer.into(),
            service_id: service_id.into(),
            database,
            remote: NyxIdStandingClient::new(&base, issuer.into(), service_id.into()).unwrap(),
            tokens: Arc::new(FixtureToken),
            hint_recorded: tokio::sync::Notify::new(),
        };
        Self {
            standing: client(database),
            replica: client(reader.database(&name)),
            peer,
            server,
        }
    }

    async fn finish(self) {
        self.server.abort();
        let _ = self.server.await;
        self.standing.database.drop().await.unwrap();
    }
}

async fn snapshot(standing: &CreditStanding) -> ClientSession {
    let mut session = standing.database.client().start_session().await.unwrap();
    session
        .start_transaction()
        .read_concern(ReadConcern::snapshot())
        .await
        .unwrap();
    session
}

async fn read_admission(
    standing: &CreditStanding,
    payer: &SubjectId,
    credit: &CreditPreflight,
) -> CreditAdmission {
    let mut session = snapshot(standing).await;
    let outcome = standing
        .read_admission_in_session(&mut session, payer, credit, clock().unwrap())
        .await
        .unwrap();
    session.abort_transaction().await.unwrap();
    outcome
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn credit_adapter_keeps_unreadable_standing_nonblocking_without_a_restriction() {
    let f = Fixture::start().await;
    let payer = SubjectId::new(PAYER);
    f.standing
        .record_hint(CreditStandingHint {
            id: "fixture-advisory-3".into(),
            owner: payer.clone(),
            revision: 3,
            restricted_since_revision: Some(3),
        })
        .await
        .unwrap();
    let store = f.replica.store(&f.replica.database);

    for (status, body) in [
        (StatusCode::OK, json!({"incomplete": true})),
        (StatusCode::SERVICE_UNAVAILABLE, Value::Null),
    ] {
        f.peer.respond(status, body);
        for start in [CreditStart::Ordinary, CreditStart::FreshRuntime] {
            let admission = f.replica.preflight(&payer, start).await.unwrap();
            assert_eq!(admission.read, CreditRead::Unknown);
            assert_eq!(
                read_admission(&f.replica, &payer, &admission).await,
                CreditAdmission::Allowed,
            );
        }
        assert!(f.standing.refresh_restriction(&payer).await.unwrap().is_none());
        assert_eq!(store.read(PAYER).await.unwrap().highest_revision, 3);
        assert_eq!(store.read(PAYER).await.unwrap().last, None);
    }
    f.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn credit_adapter_retains_a_newer_hint_through_stale_answers_and_unknown() {
    let f = Fixture::start().await;
    let payer = SubjectId::new(PAYER);
    f.peer
        .respond(StatusCode::OK, answer(7, "normal", "not_billed"));
    let initial = f
        .standing
        .preflight(&payer, CreditStart::Ordinary)
        .await
        .unwrap();
    assert_eq!(
        read_admission(&f.replica, &payer, &initial).await,
        CreditAdmission::Allowed
    );

    f.standing
        .record_hint(CreditStandingHint {
            id: "fixture-standing-8".into(),
            owner: payer.clone(),
            revision: 8,
            restricted_since_revision: None,
        })
        .await
        .unwrap();
    assert_eq!(f.peer.reads.load(Ordering::Relaxed), 1);
    let store = f.replica.store(&f.replica.database);
    let observed = store.read(PAYER).await.unwrap();
    assert_eq!(observed.highest_revision, 8);
    assert_eq!(observed.last.unwrap().revision, 7);

    let obsolete = f
        .replica
        .preflight(&payer, CreditStart::Ordinary)
        .await
        .unwrap();
    assert_eq!(obsolete.read, CreditRead::Unknown);
    assert_eq!(
        read_admission(&f.replica, &payer, &obsolete).await,
        CreditAdmission::Allowed
    );

    f.peer.respond(StatusCode::SERVICE_UNAVAILABLE, Value::Null);
    for start in [CreditStart::Ordinary, CreditStart::FreshRuntime] {
        let unknown = f.replica.preflight(&payer, start).await.unwrap();
        assert_eq!(unknown.read, CreditRead::Unknown);
        assert_eq!(
            read_admission(&f.replica, &payer, &unknown).await,
            CreditAdmission::Allowed
        );
    }
    assert!(f
        .replica
        .refresh_restriction(&payer)
        .await
        .unwrap()
        .is_none());
    assert_eq!(store.read(PAYER).await.unwrap(), observed);
    let expired = observed.last.unwrap().valid_until_ms;
    let mut session = snapshot(&f.replica).await;
    let unknown = CreditPreflight {
        payer: payer.clone(),
        start: CreditStart::Ordinary,
        read: CreditRead::Unknown,
    };
    assert_eq!(
        f.replica
            .read_admission_in_session(&mut session, &payer, &unknown, expired + 86_400_000)
            .await
            .unwrap(),
        CreditAdmission::Allowed,
    );
    session.abort_transaction().await.unwrap();

    f.peer
        .respond(StatusCode::OK, answer(8, "normal", "available"));
    let fresh = f
        .replica
        .preflight(&payer, CreditStart::FreshRuntime)
        .await
        .unwrap();
    assert_eq!(
        read_admission(&f.standing, &payer, &fresh).await,
        CreditAdmission::Allowed
    );
    assert_eq!(
        read_admission(&f.standing, &SubjectId::new("different-payer"), &fresh).await,
        CreditAdmission::Unavailable
    );
    assert_eq!(
        store.read(PAYER).await.unwrap().last.unwrap().state,
        CreditState::Normal
    );
    f.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn ordinary_admission_recovers_a_missed_top_up_without_an_active_sandbox() {
    let f = Fixture::start().await;
    let payer = SubjectId::new(PAYER);
    f.peer
        .respond(StatusCode::OK, answer(7, "restricted", "used_up"));
    let restricted = f
        .standing
        .preflight(&payer, CreditStart::Ordinary)
        .await
        .unwrap();
    assert_eq!(
        read_admission(&f.replica, &payer, &restricted).await,
        CreditAdmission::Restricted
    );
    assert_eq!(f.peer.reads.load(Ordering::Relaxed), 1);

    // There is no running Sandbox, background refresh, or hint delivery.
    f.peer
        .respond(StatusCode::OK, answer(8, "normal", "available"));
    let refreshed = f
        .replica
        .preflight(&payer, CreditStart::Ordinary)
        .await
        .unwrap();
    assert!(matches!(
        refreshed.read,
        CreditRead::Refreshed(CreditObservation { revision: 8, .. })
    ));
    assert_eq!(
        read_admission(&f.standing, &payer, &refreshed).await,
        CreditAdmission::Allowed
    );
    assert_eq!(f.peer.reads.load(Ordering::Relaxed), 2);

    let cached = f
        .standing
        .preflight(&payer, CreditStart::Ordinary)
        .await
        .unwrap();
    assert_eq!(cached.read, CreditRead::Cached);
    assert_eq!(
        read_admission(&f.replica, &payer, &cached).await,
        CreditAdmission::Allowed
    );
    assert_eq!(f.peer.reads.load(Ordering::Relaxed), 2);
    f.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn account_deletion_excludes_an_in_flight_standing_answer_and_later_hint() {
    use layer2_core::account_deletion::{AccountDeletionStatus, AccountDeletionStore};
    use mongodb::bson::{doc, Document};
    use std::time::Duration;

    let f = Fixture::start().await;
    let payer = SubjectId::new(PAYER);
    let deletion =
        crate::store::account_deletions::MongoAccountDeletionStore::open(&f.replica.database)
            .await
            .unwrap();
    f.peer
        .respond(StatusCode::OK, answer(7, "normal", "available"));
    let (entered, request_started) = oneshot::channel();
    let (release, resume) = oneshot::channel();
    *f.peer.held_read.lock().unwrap() = Some(HeldStandingRead {
        entered,
        release: resume,
    });

    let (preflight, receipt) =
        tokio::join!(f.standing.preflight(&payer, CreditStart::Ordinary), async {
            tokio::time::timeout(Duration::from_secs(10), request_started)
                .await
                .unwrap()
                .unwrap();
            let receipt = deletion
                .request(&payer, "fixture-delete", "2026-12-31T00:00:00Z")
                .await
                .unwrap();
            release.send(()).unwrap();
            receipt
        });
    assert_eq!(receipt.status, AccountDeletionStatus::Running);
    let preflight = preflight.unwrap();
    assert_eq!(preflight.read, CreditRead::Unavailable);
    assert_eq!(
        read_admission(&f.replica, &payer, &preflight).await,
        CreditAdmission::Unavailable
    );

    f.replica
        .record_hint(CreditStandingHint {
            id: "fixture-standing-8".into(),
            owner: payer,
            revision: 8,
            restricted_since_revision: None,
        })
        .await
        .unwrap();
    assert_eq!(
        f.replica
            .database
            .collection::<Document>(CREDIT_STANDING_COLLECTION)
            .count_documents(doc! {})
            .await
            .unwrap(),
        0
    );
    assert_eq!(f.peer.reads.load(Ordering::Relaxed), 1);
    f.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn paced_usage_keeps_the_cursor_when_a_low_owner_page_is_empty() {
    use crate::store::sandbox_usage::checkpoint::LowCheckpointOwners;

    let f = Fixture::start().await;
    let now = clock().unwrap();
    let low = StandingEvidence {
        revision: 7,
        restricted_since_revision: None,
        exhausted_credit: false,
        observed_at_ms: now,
        valid_until_ms: now + 300_000,
        state: CreditState::Normal,
        low: true,
    };
    let store = f.standing.store(&f.standing.database);
    for offset in 0..100 {
        let payer = format!("held-{offset:03}");
        assert!(matches!(
            store.record_answer(&payer, low, now).await.unwrap(),
            StandingUpdate::Stored(_)
        ));
        store.record_hint(&payer, 8).await.unwrap();
    }
    let database = &f.standing.database;
    let other_issuer =
        CreditStandingStore::new(database, "https://second.example".into(), SERVICE.into());
    let other_service = CreditStandingStore::new(database, ISSUER.into(), "other-service".into());
    for (writer, payer) in [
        (store, "next-low-owner"),
        (other_issuer, "foreign-issuer-owner"),
        (other_service, "foreign-service-owner"),
    ] {
        assert!(matches!(
            writer.record_answer(payer, low, now).await.unwrap(),
            StandingUpdate::Stored(_)
        ));
    }

    let first = f.replica.page("").await.unwrap();
    assert!(first.owners.is_empty());
    assert_eq!(first.next_after.as_deref(), Some("held-099"));

    let second = f
        .replica
        .page(first.next_after.as_deref().unwrap())
        .await
        .unwrap();
    assert_eq!(second.owners.len(), 1);
    assert_eq!(second.owners[0].payer, "next-low-owner");
    assert_eq!(second.owners[0].valid_until_ms, low.valid_until_ms);
    assert_eq!(second.next_after, None);
    assert_eq!(f.peer.reads.load(Ordering::Relaxed), 0);
    f.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn credit_adapter_does_not_fence_a_stop_after_a_newer_yes_commits() {
    let f = Fixture::start().await;
    let payer = SubjectId::new(PAYER);
    f.peer
        .respond(StatusCode::OK, answer(7, "restricted", "used_up"));
    let restricted = f
        .standing
        .refresh_restriction(&payer)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(restricted.restricted_since_revision, Some(7));
    let stop_clock_ms = restricted.observed_at_ms + 1_000;
    let target = CreditStopTarget {
        sandbox: layer2_core::SandboxId("fixture-sandbox".into()),
        sandbox_created_at: "2026-12-30T00:00:00Z".into(),
        runtime_generation: 1,
        action: CreditStopAction::Pause,
    };
    let mut session = snapshot(&f.standing).await;
    let different_episode = CreditObservation {
        restricted_since_revision: Some(6),
        ..restricted
    };
    assert!(!f
        .standing
        .fence_credit_stop_in_session(&mut session, &payer, different_episode, &target, stop_clock_ms)
        .await
        .unwrap());
    assert!(f
        .standing
        .fence_credit_stop_in_session(&mut session, &payer, restricted, &target, stop_clock_ms)
        .await
        .unwrap());
    session.abort_transaction().await.unwrap();

    // Retained restriction can withhold ordinary work during a 503,
    // while stopping a running Sandbox requires a successful current read.
    f.peer.respond(StatusCode::SERVICE_UNAVAILABLE, Value::Null);
    assert!(f
        .standing
        .refresh_restriction(&payer)
        .await
        .unwrap()
        .is_none());
    let ordinary = f
        .standing
        .preflight(&payer, CreditStart::Ordinary)
        .await
        .unwrap();
    assert_eq!(ordinary.read, CreditRead::Unknown);
    assert_eq!(
        read_admission(&f.replica, &payer, &ordinary).await,
        CreditAdmission::Restricted
    );
    let wake = f
        .standing
        .preflight(&payer, CreditStart::FreshRuntime)
        .await
        .unwrap();
    assert_eq!(
        read_admission(&f.replica, &payer, &wake).await,
        CreditAdmission::Unavailable
    );

    let mut stale = snapshot(&f.standing).await;
    let captured = f
        .standing
        .store_for_session(&stale)
        .read_in_session(&mut stale, PAYER)
        .await
        .unwrap();
    assert_eq!(captured.highest_revision, 7);
    assert_eq!(captured.last.unwrap().state, CreditState::Restricted);

    f.peer
        .respond(StatusCode::OK, answer(8, "normal", "available"));
    let fresh = f
        .replica
        .preflight(&payer, CreditStart::FreshRuntime)
        .await
        .unwrap();
    assert_eq!(
        read_admission(&f.replica, &payer, &fresh).await,
        CreditAdmission::Allowed
    );
    let refusal = f
        .standing
        .fence_credit_stop_in_session(&mut stale, &payer, restricted, &target, stop_clock_ms)
        .await;
    match refusal {
        Ok(false) => {}
        Err(error) => assert!(error.contains_label(TRANSIENT_TRANSACTION_ERROR), "{error}"),
        Ok(true) => panic!("an older snapshot fenced a stop after top-up"),
    }
    let _ = stale.abort_transaction().await;

    let mut current = snapshot(&f.standing).await;
    assert!(!f
        .standing
        .fence_credit_stop_in_session(&mut current, &payer, restricted, &target, stop_clock_ms,)
        .await
        .unwrap());
    current.abort_transaction().await.unwrap();
    f.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn credit_exhaustion_notices_use_the_exact_episode_and_skip_wallet_holds() {
    use mongodb::bson::{doc, Document};

    let f = Fixture::with_exhaustion_notices(true).await;
    let payer = SubjectId::new(PAYER);
    let items = f
        .replica
        .database
        .collection::<Document>(cma_notifications::rules::notification_schema().items);

    let mut wallet_hold = answer(7, "restricted", "wallet_on_hold");
    wallet_hold["low"] = json!(false);
    f.peer.respond(StatusCode::OK, wallet_hold);
    let restriction = f.standing.refresh_restriction(&payer).await.unwrap().unwrap();
    assert_eq!(restriction.restricted_since_revision, Some(7));
    assert_eq!(items.count_documents(doc! {}).await.unwrap(), 0);

    let store = f.replica.store(&f.replica.database);
    let held = store.read(PAYER).await.unwrap();
    f.peer.respond(StatusCode::SERVICE_UNAVAILABLE, Value::Null);
    assert!(f
        .replica
        .refresh_restriction(&payer)
        .await
        .unwrap()
        .is_none());
    let wake = f
        .replica
        .preflight(&payer, CreditStart::FreshRuntime)
        .await
        .unwrap();
    assert_eq!(wake.read, CreditRead::Unknown);
    assert_eq!(
        read_admission(&f.replica, &payer, &wake).await,
        CreditAdmission::Unavailable
    );
    let ordinary = f
        .replica
        .preflight(&payer, CreditStart::Ordinary)
        .await
        .unwrap();
    assert_eq!(ordinary.read, CreditRead::Unknown);
    assert_eq!(
        read_admission(&f.replica, &payer, &ordinary).await,
        CreditAdmission::Restricted
    );
    assert_eq!(store.read(PAYER).await.unwrap(), held);
    assert_eq!(items.count_documents(doc! {}).await.unwrap(), 0);

    let mut exhausted = answer(8, "restricted", "credits_exhausted");
    exhausted["restricted_since_revision"] = json!("7");
    f.peer.respond(StatusCode::OK, exhausted);
    for _ in 0..2 {
        let restriction = f.standing.refresh_restriction(&payer).await.unwrap().unwrap();
        assert_eq!(restriction.revision, 8);
        assert_eq!(restriction.restricted_since_revision, Some(7));
    }
    assert_eq!(items.count_documents(doc! {}).await.unwrap(), 1);
    let item = items
        .find_one(doc! {
            "_id": {
                "kind": "credit_used_up",
                "object": ISSUER,
                "cause": {"owner": PAYER, "service": SERVICE, "id": "7"},
            },
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(item.get_str("recipient").unwrap(), PAYER);

    // The next Revive preflight must ask again even after a 503 with a retained refusal.
    f.peer.respond(StatusCode::SERVICE_UNAVAILABLE, Value::Null);
    let denied = f
        .replica
        .preflight(&payer, CreditStart::FreshRuntime)
        .await
        .unwrap();
    assert_eq!(denied.read, CreditRead::Unknown);
    assert_eq!(
        read_admission(&f.replica, &payer, &denied).await,
        CreditAdmission::Unavailable
    );
    let reads = f.peer.reads.load(Ordering::Relaxed);
    f.peer.respond(StatusCode::OK, answer(9, "normal", "available"));
    let renewed = f
        .replica
        .preflight(&payer, CreditStart::FreshRuntime)
        .await
        .unwrap();
    assert!(matches!(
        renewed.read,
        CreditRead::Refreshed(CreditObservation { revision: 9, .. })
    ));
    assert_eq!(
        read_admission(&f.replica, &payer, &renewed).await,
        CreditAdmission::Allowed
    );
    assert_eq!(f.peer.reads.load(Ordering::Relaxed), reads + 1);
    assert_eq!(items.count_documents(doc! {}).await.unwrap(), 1);
    f.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn credit_notice_accepts_the_configured_identity_byte_bounds() {
    use mongodb::bson::{doc, Document};

    // MongoDB server error-codes reference: DocumentValidationFailure (121).
    const DOCUMENT_VALIDATION_FAILURE: i32 = 121;

    for bytes in [255, 256] {
        let issuer = format!("{ISSUER}/{}", "i".repeat(bytes - ISSUER.len() - 1));
        let service = format!("{}{}", "é".repeat(bytes / 2), "s".repeat(bytes % 2));
        let f = Fixture::with_standing_identity(true, &issuer, &service).await;
        let payer = SubjectId::new(PAYER);
        let mut exhausted = answer(7, "restricted", "credits_exhausted");
        exhausted["owner_ref"]["issuer"] = json!(&issuer);
        exhausted["service_id"] = json!(&service);
        f.peer.respond(StatusCode::OK, exhausted);

        let collection = cma_notifications::rules::notification_schema().items;
        if bytes == 256 {
            let database = &f.standing.database;
            database
                .run_command(doc! {
                    "collMod": collection,
                    "validator": {"recipient": {"$exists": false}},
                })
                .await
                .unwrap();
            let error = f.standing.refresh_restriction(&payer).await.unwrap_err();
            assert_eq!(
                cma_kit_mongo::transactions::driver_code(&error),
                Some(DOCUMENT_VALIDATION_FAILURE),
            );
            database
                .run_command(doc! {"collMod": collection, "validator": {}})
                .await
                .unwrap();
        }

        // At 256 bytes this retries the same episode on the same payer and service.
        let observed = f
            .standing
            .refresh_restriction(&payer)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(observed.restricted_since_revision, Some(7));
        let rows = f
            .replica
            .database
            .collection::<Document>(CREDIT_STANDING_COLLECTION);
        let standing = rows
            .find_one(doc! {
                "_id.service": &service, "_id.issuer": &issuer, "_id.payer": PAYER,
            })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(standing.get_i64("last_exhaustion_episode").unwrap(), 7);
        let clock = rows
            .find_one(doc! {
                "_id.issuer": &issuer, "_id.payer": PAYER, "_id.credit_notice_clock": true,
            })
            .await
            .unwrap()
            .unwrap();
        assert!(clock.get_i64("last_credit_notice_ms").unwrap() > 0);
        let items = f.replica.database.collection::<Document>(collection);
        let item = items
            .find_one(doc! {
                "_id": {
                    "kind": "credit_used_up",
                    "object": &issuer,
                    "cause": {"owner": PAYER, "service": &service, "id": "7"},
                },
            })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(item.get_str("recipient").unwrap(), PAYER);
        assert_eq!(items.count_documents(doc! {}).await.unwrap(), 1);
        f.finish().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn credit_notice_without_a_plan_rolls_back_standing_and_both_latches() {
    use mongodb::bson::{doc, Document};

    // The fixture bypasses startup validation to drive the sink's refusal.
    let issuer = format!("{ISSUER}/{}", "i".repeat(257 - ISSUER.len() - 1));
    let f = Fixture::with_standing_identity(true, &issuer, SERVICE).await;
    let payer = SubjectId::new(PAYER);
    let mut normal = answer(6, "normal", "ok");
    normal["owner_ref"]["issuer"] = json!(&issuer);
    f.peer.respond(StatusCode::OK, normal);
    let before = f
        .standing
        .preflight(&payer, CreditStart::FreshRuntime)
        .await
        .unwrap();
    assert_eq!(
        read_admission(&f.replica, &payer, &before).await,
        CreditAdmission::Allowed
    );

    let rows = f
        .replica
        .database
        .collection::<Document>(CREDIT_STANDING_COLLECTION);
    let standing_key = doc! {"_id.service": SERVICE, "_id.issuer": &issuer, "_id.payer": PAYER};
    let baseline = rows.find_one(standing_key.clone()).await.unwrap().unwrap();
    assert!(!baseline.contains_key("last_exhaustion_episode"));
    let mut exhausted = answer(7, "restricted", "credits_exhausted");
    exhausted["owner_ref"]["issuer"] = json!(&issuer);
    f.peer.respond(StatusCode::OK, exhausted);

    let error = f.standing.refresh_restriction(&payer).await.unwrap_err();
    assert_eq!(
        error.get_custom::<&str>(),
        Some(&"credit exhaustion notice has no write plan"),
    );
    assert_eq!(rows.find_one(standing_key).await.unwrap(), Some(baseline));
    assert_eq!(
        rows.find_one(doc! {
            "_id.issuer": &issuer, "_id.payer": PAYER, "_id.credit_notice_clock": true,
        })
        .await
        .unwrap(),
        None,
    );
    let items = f
        .replica
        .database
        .collection::<Document>(cma_notifications::rules::notification_schema().items);
    assert_eq!(items.count_documents(doc! {}).await.unwrap(), 0);
    f.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn usage_receipt_wake_coalesces_and_refreshes_without_an_active_sandbox() {
    use std::time::Duration;
    use tokio::sync::watch;

    let f = Fixture::start().await;
    let sandboxes = crate::store::MongoSandboxStore::open(
        f.standing.database.client(),
        f.standing.database.name(),
    )
    .await
    .unwrap();
    f.peer
        .respond(StatusCode::OK, answer(22, "normal", "available"));
    let store = f.replica.store(&f.replica.database);
    let Fixture {
        standing,
        replica,
        peer,
        server,
    } = f;
    let (worker, receipts) = CreditRefreshWorker::new(Arc::new(standing), Arc::new(sandboxes));
    for _ in 0..3 {
        receipts.try_send(SubjectId::new(PAYER)).unwrap();
    }
    let (shutdown, signal) = watch::channel(false);
    let running = worker.spawn(signal);
    let refreshed = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let saved = store.read(PAYER).await.unwrap();
            if saved.highest_revision == 22 {
                break saved;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    shutdown.send(true).unwrap();
    running.await.unwrap();
    server.abort();
    let _ = server.await;
    replica.database.drop().await.unwrap();
    let saved = refreshed.expect("receipt wake should persist standing");
    assert_eq!(saved.last.unwrap().state, CreditState::Normal);
    assert_eq!(peer.reads.load(Ordering::Relaxed), 1);
}
