//! Create Phase C reservations of a staged prepared Create, observed on a
//! dedicated client: an attempt without the operation's custody starts no
//! transaction and classifies by reads alone, an attempt whose reservation
//! is replaced or whose custody lapses or moves before its start never
//! starts its transaction, and a same-process observer never ends a session
//! whose reservation reply is outstanding.
use super::PUBLICATION_SESSION;
use crate::sandbox::prepared_create_replay_test_support::ExecutedCreate;
use crate::sandbox::worker::fenced_timeout::{constructed, Confirmed, OperationContext};
use crate::sandbox::worker::native_create::PreparedCreateReceipt;
use crate::store::sandbox_mongo::MongoSandboxStore;
use futures_util::{FutureExt, TryStreamExt};
use layer2_core::sandbox::store::SandboxEventStore;
use layer2_core::sandbox::{SandboxEvent, SandboxStoreError};
use mongodb::bson::{doc, oid::ObjectId, Document};
use mongodb::event::{command::CommandEvent, EventHandler};
use mongodb::options::{ClientOptions, WriteConcern};
use mongodb::Collection;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, LazyLock, Mutex};
use tokio::sync::oneshot;

#[test]
fn transaction_snapshot_requires_the_original_reservation_document() {
    use cma_operation_runner::fenced_timeout::create_terminal_store_rules::CreatePublicationGuardStep::{
        Refuse, Stage,
    };

    let token = ObjectId::new();
    let original = doc! {
        "token": token,
        "op_fence": 17_i64,
        "lsid": {"id": "synthetic-session"},
    };
    let reservation = super::PublicationSession::running(original.clone()).unwrap();
    let exact = doc! {PUBLICATION_SESSION: original.clone()};
    let missing = doc! {};
    let malformed = doc! {PUBLICATION_SESSION: "synthetic"};
    let mut replaced = original.clone();
    replaced.insert("token", ObjectId::new());
    let mut changed_session = original.clone();
    changed_session.insert("lsid", doc! {"id": "other-session"});
    let mut extra = original;
    extra.insert("unrecognised", 1);

    assert_eq!(reservation.snapshot_guard(Some(&exact)), Stage);
    assert_eq!(reservation.snapshot_guard(None), Refuse);
    for foreign in [
        missing,
        malformed,
        doc! {PUBLICATION_SESSION: replaced},
        doc! {PUBLICATION_SESSION: changed_session},
        doc! {PUBLICATION_SESSION: extra},
    ] {
        assert_eq!(reservation.snapshot_guard(Some(&foreign)), Refuse);
    }
}

tokio::task_local! {
    pub(super) static RUNNING_OVERRIDE: Arc<Mutex<std::collections::HashSet<ObjectId>>>;
}

/// A change set through the fixture's own client on its Sandbox in the next
/// reservation-to-start interval there.
type Replacement = (Collection<Document>, Document);
static REPLACEMENTS: LazyLock<Mutex<HashMap<String, Replacement>>> = LazyLock::new(Mutex::default);
static REPLAY_REPLACEMENTS: LazyLock<Mutex<HashMap<String, Replacement>>> =
    LazyLock::new(Mutex::default);

pub(super) async fn interval(ctx: &OperationContext) {
    replace(ctx, &REPLACEMENTS).await;
}

pub(super) async fn before_settled_replay(ctx: &OperationContext) {
    replace(ctx, &REPLAY_REPLACEMENTS).await;
}

async fn replace(ctx: &OperationContext, replacements: &Mutex<HashMap<String, Replacement>>) {
    let planted = replacements.lock().unwrap().remove(ctx.sandbox_id.as_str());
    if let Some((sandboxes, change)) = planted {
        let replaced = sandboxes
            .update_one(doc! {"_id": ctx.sandbox_id.as_str()}, doc! {"$set": change})
            .write_concern(WriteConcern::majority())
            .await
            .unwrap();
        assert_eq!(replaced.modified_count, 1);
    }
}

/// Holds the next reservation on a Sandbox after its write is applied and
/// before the writer handles the reply: it signals, then waits for release.
type Pause = (oneshot::Sender<()>, oneshot::Receiver<()>);
static PAUSES: LazyLock<Mutex<HashMap<String, Pause>>> = LazyLock::new(Mutex::default);
static CLEAR_PAUSES: LazyLock<Mutex<HashMap<String, Pause>>> = LazyLock::new(Mutex::default);

pub(super) async fn reserved(ctx: &OperationContext) {
    pause_at(ctx, &PAUSES).await;
}

pub(super) async fn before_clear(ctx: &OperationContext) {
    pause_at(ctx, &CLEAR_PAUSES).await;
}

async fn pause_at(ctx: &OperationContext, pauses: &Mutex<HashMap<String, Pause>>) {
    let pause = pauses.lock().unwrap().remove(ctx.sandbox_id.as_str());
    if let Some((reached, release)) = pause {
        reached.send(()).unwrap();
        release.await.unwrap();
    }
}

fn now_ms() -> i64 {
    mongodb::bson::DateTime::now().timestamp_millis()
}

/// An attempt record of the fixture's operation under its fence.
fn record(fixture: &ExecutedCreate, lsid: Document, owner: &str) -> Document {
    let lease = &fixture.operation.lease;
    doc! {
        "op_id": &lease.op_id,
        "op_fence": i64::try_from(lease.op_fence).unwrap(),
        "deadline_at_ms": lease.deadline_at_ms,
        "owner_member": owner,
        "owner_epoch": i64::try_from(fixture.operation.owner_epoch).unwrap(),
        "token": ObjectId::new(),
        "lsid": lsid,
    }
}

/// The Create's durable rows: its parent, Workspace, Worktree, Agent and
/// prepared reservation collections in id order, its commands and events.
#[derive(Debug, PartialEq)]
struct Rows {
    collections: Vec<Vec<Document>>,
    events: Vec<SandboxEvent>,
}

impl Rows {
    /// Remove and return the parent's reservation record.
    fn take_record(&mut self, id: &str) -> Option<Document> {
        let parent = self.collections[0]
            .iter_mut()
            .find(|row| row.get_str("_id").ok() == Some(id))
            .unwrap();
        let record = parent.remove(PUBLICATION_SESSION)?;
        record.as_document().cloned()
    }
}

/// Built and boxed outside the awaiting test frame, like every heavy child
/// future here, so a test runs on the default test thread stack.
fn rows(fixture: &ExecutedCreate) -> Pin<Box<impl Future<Output = Rows> + '_>> {
    constructed(|| rows_of(fixture))
}

async fn rows_of(fixture: &ExecutedCreate) -> Rows {
    let store = &fixture.store;
    let commands = fixture.database.collection::<Document>("agent_commands");
    let mut collections = Vec::new();
    for collection in [
        &store.sandboxes,
        &store.workspaces,
        &store.worktrees,
        &store.agents,
        &store.native_prepared,
        &commands,
    ] {
        let found = collection
            .find(doc! {})
            .sort(doc! {"_id": 1})
            .await
            .unwrap();
        collections.push(found.try_collect().await.unwrap());
    }
    let id = &fixture.receipt.parent.id;
    let events = store.sandbox_events(id, 0, 200).await.unwrap();
    Rows {
        collections,
        events,
    }
}

/// A store on a dedicated client that records every command it sends.
struct Observed {
    store: MongoSandboxStore,
    sent: Arc<Mutex<Vec<(String, Document)>>>,
}

fn observed(database: &mongodb::Database) -> Pin<Box<impl Future<Output = Observed> + '_>> {
    constructed(|| observed_on(database))
}

fn executed() -> Pin<Box<impl Future<Output = ExecutedCreate>>> {
    constructed(ExecutedCreate::new)
}

/// One Phase C attempt of the fixture's operation through `store`.
fn publish<'a>(
    store: &'a MongoSandboxStore,
    fixture: &'a ExecutedCreate,
    receipt: PreparedCreateReceipt,
) -> Pin<Box<impl Future<Output = Result<Confirmed<()>, SandboxStoreError>> + 'a>> {
    constructed(move || {
        store.commit_prepared_create(&fixture.operation, &fixture.custody, receipt, &fixture.at)
    })
}

async fn observed_on(database: &mongodb::Database) -> Observed {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let mut options = ClientOptions::parse(uri).await.unwrap();
    let sent = Arc::new(Mutex::new(Vec::new()));
    let sink = sent.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            let command = (event.command_name.clone(), event.command.clone());
            sink.lock().unwrap().push(command);
        }
    }));
    let client = mongodb::Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&client, database.name())
        .await
        .unwrap();
    sent.lock().unwrap().clear();
    Observed { store, sent }
}

impl Observed {
    /// Transactions started, session kills and write commands sent.
    fn effects(&self) -> (usize, usize, Vec<String>) {
        let sent = self.sent.lock().unwrap();
        let starts = sent
            .iter()
            .filter(|(_, body)| matches!(body.get_bool("startTransaction"), Ok(true)))
            .count();
        let kills = sent.iter().filter(|(name, _)| name == "killSessions");
        let writes = ["insert", "update", "findAndModify", "delete"];
        let written = sent
            .iter()
            .filter(|(name, _)| writes.contains(&name.as_str()))
            .map(|(name, _)| name.clone())
            .collect();
        (starts, kills.count(), written)
    }

    fn assert_reads_only(&self) {
        let (starts, kills, writes) = self.effects();
        assert_eq!((starts, kills), (0, 0), "{:?}", self.sent.lock().unwrap());
        assert!(writes.is_empty(), "{writes:?}");
    }

    fn commit<'a>(
        &'a self,
        fixture: &'a ExecutedCreate,
    ) -> Pin<Box<impl Future<Output = Result<Confirmed<()>, SandboxStoreError>> + 'a>> {
        publish(&self.store, fixture, fixture.receipt())
    }
}

/// Without the operation's custody an attempt starts no transaction, writes
/// nothing and ends no session. A parent that still records an earlier
/// attempt, whose transaction holds it, is withheld; one without a record
/// is superseded, exactly as the terminal guard decides.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn stale_custody_starts_no_transaction_and_withholds_an_unresolved_record() {
    let fixture = executed().await;
    let id = fixture.receipt.parent.id.as_str();
    let sandboxes = &fixture.store.sandboxes;
    let mut held = fixture.database.client().start_session().await.unwrap();
    let owner = fixture.operation.lease.owner_member.clone();
    let earlier = record(&fixture, held.id().clone(), &owner);
    // The lease lapses: the operation's custody is gone.
    let lapsed = doc! {PUBLICATION_SESSION: &earlier, "op_lease.lease_until_ms": now_ms() - 1_000};
    let written = sandboxes
        .update_one(doc! {"_id": id}, doc! {"$set": lapsed})
        .write_concern(WriteConcern::majority())
        .await
        .unwrap();
    assert_eq!(written.modified_count, 1);
    // Opened first: opening a store checks its indexes.
    let attempt = observed(&fixture.database).await;
    // The recorded attempt's transaction still holds the parent.
    held.start_transaction().await.unwrap();
    let holds = doc! {"$set": {"held_by_recorded_attempt": true}};
    sandboxes
        .update_one(doc! {"_id": id}, holds)
        .session(&mut held)
        .await
        .unwrap();
    let before = rows(&fixture).await;
    let withheld = attempt.commit(&fixture).await;
    assert!(
        matches!(&withheld, Err(SandboxStoreError::Unavailable(message))
            if message.contains("abort is unconfirmed")),
        "{withheld:?}"
    );
    attempt.assert_reads_only();
    held.abort_transaction().await.unwrap();
    assert_eq!(rows(&fixture).await, before);
    eprintln!("stale custody with an unresolved record: {withheld:?}, reads only");

    let cleared = doc! {"$unset": {PUBLICATION_SESSION: ""}};
    sandboxes
        .update_one(doc! {"_id": id}, cleared)
        .write_concern(WriteConcern::majority())
        .await
        .unwrap();
    let before = rows(&fixture).await;
    let attempt = observed(&fixture.database).await;
    assert_eq!(attempt.commit(&fixture).await, Ok(Confirmed::Superseded));
    attempt.assert_reads_only();
    assert_eq!(rows(&fixture).await, before);
    fixture.database.drop().await.unwrap();
}

/// An attempt whose reservation is replaced between its reservation write
/// and its transaction start never starts that transaction: it rereads its
/// exact record first, leaves the replacement in place and changes nothing
/// else. Once the replacement is resolved, the operation publishes.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn a_reservation_replaced_before_its_start_never_starts_a_transaction() {
    let fixture = executed().await;
    let id = fixture.receipt.parent.id.as_str();
    let sandboxes = fixture.store.sandboxes.clone();
    let before = rows(&fixture).await;
    let replacement = record(
        &fixture,
        doc! {"id": "replacing-attempt"},
        "replacing-member",
    );
    let planted = (
        sandboxes.clone(),
        doc! {PUBLICATION_SESSION: replacement.clone()},
    );
    REPLACEMENTS.lock().unwrap().insert(id.to_owned(), planted);
    let attempt = observed(&fixture.database).await;
    let refused = attempt.commit(&fixture).await;
    assert!(
        matches!(&refused, Err(SandboxStoreError::Unavailable(message))
            if message.contains("changed before its transaction")),
        "{refused:?}"
    );
    assert!(!REPLACEMENTS.lock().unwrap().contains_key(id));
    let (starts, kills, writes) = attempt.effects();
    assert_eq!((starts, kills), (0, 0));
    assert_eq!(
        writes,
        ["findAndModify"],
        "only the reservation was written"
    );
    let mut after = rows(&fixture).await;
    assert_eq!(after.take_record(id), Some(replacement));
    assert_eq!(after, before);
    eprintln!("replaced starter: {refused:?}, transactions started 0");

    let resolved = doc! {"$unset": {PUBLICATION_SESSION: ""}};
    sandboxes
        .update_one(doc! {"_id": id}, resolved)
        .write_concern(WriteConcern::majority())
        .await
        .unwrap();
    let published = publish(&fixture.store, &fixture, fixture.receipt()).await;
    assert_eq!(published, Ok(Confirmed::Applied(())));
    let mut settled = rows(&fixture).await;
    assert_eq!(settled.take_record(id), None);
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn a_changed_create_parent_refuses_all_companion_writes() {
    let fixture = executed().await;
    let id = fixture.receipt.parent.id.as_str();
    let sandboxes = fixture.store.sandboxes.clone();
    let mut before = rows(&fixture).await;
    let stored = before.collections[0]
        .iter_mut()
        .find(|row| row.get_str("_id").ok() == Some(id))
        .unwrap();
    let original_activity = &fixture.receipt.parent.last_activity_at;
    let changed_activity = if original_activity == "2027-01-01T18:00:01.000Z" {
        "2027-01-01T18:00:02.000Z"
    } else {
        "2027-01-01T18:00:01.000Z"
    };
    stored
        .get_document_mut("record")
        .unwrap()
        .insert("last_activity_at", changed_activity);
    assert_eq!(
        crate::store::sandboxes::read_sandbox(stored)
            .unwrap()
            .last_activity_at,
        changed_activity
    );

    let planted = (
        sandboxes,
        doc! { "record.last_activity_at": changed_activity },
    );
    REPLACEMENTS.lock().unwrap().insert(id.to_owned(), planted);
    let attempt = observed(&fixture.database).await;
    assert!(matches!(
        attempt.commit(&fixture).await,
        Err(SandboxStoreError::Conflict)
    ));
    assert!(!REPLACEMENTS.lock().unwrap().contains_key(id));

    let (starts, kills, _) = attempt.effects();
    assert_eq!((starts, kills), (1, 0));
    {
        let sent = attempt.sent.lock().unwrap();
        assert!(sent.iter().any(|(name, _)| name == "abortTransaction"));
        assert!(!sent.iter().any(|(name, _)| name == "commitTransaction"));
        let transaction_writes: Vec<_> = sent
            .iter()
            .filter(|(name, command)| {
                command.get_bool("autocommit").ok() == Some(false)
                    && matches!(
                        name.as_str(),
                        "insert" | "update" | "findAndModify" | "delete"
                    )
            })
            .map(|(name, command)| (name.as_str(), command.get_str(name).unwrap()))
            .collect();
        assert_eq!(transaction_writes, [("update", "sandboxes")]);
    }

    let mut after = rows(&fixture).await;
    assert_eq!(after.take_record(id), None);
    assert_eq!(after, before);
    fixture.database.drop().await.unwrap();
}

/// An attempt whose reservation stays byte-identical while its lease lapses,
/// its original deadline passes or a successor takes custody, between its
/// reservation write and its transaction start, starts nothing: no
/// transaction, no session kill and no write after the reservation. Its
/// record is unchanged and nothing else is. With custody intact the same
/// operation publishes.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn an_unchanged_reservation_without_live_custody_never_starts_a_transaction() {
    let fixture = executed().await;
    let id = fixture.receipt.parent.id.as_str();
    let sandboxes = fixture.store.sandboxes.clone();
    let lease = &fixture.operation.lease;
    let stored = sandboxes.find_one(doc! {"_id": id}).await.unwrap().unwrap();
    let stored_lease = stored.get_document("op_lease").unwrap().clone();
    let past = now_ms() - 1_000;
    let fence = i64::try_from(lease.op_fence).unwrap();
    let cases = [
        ("lease lapsed", doc! {"op_lease.lease_until_ms": past}),
        ("deadline passed", doc! {"op_lease.deadline_at_ms": past}),
        (
            "custody moved",
            doc! {"op_lease.op_fence": fence + 1, "op_lease.owner_member": "successor-member"},
        ),
    ];
    let before = rows(&fixture).await;
    for (case, lapse) in cases {
        REPLACEMENTS
            .lock()
            .unwrap()
            .insert(id.to_owned(), (sandboxes.clone(), lapse));
        let attempt = observed(&fixture.database).await;
        let refused = attempt.commit(&fixture).await;
        assert!(
            matches!(&refused, Err(SandboxStoreError::Unavailable(message))
                if message.contains("changed before its transaction")),
            "{case}: {refused:?}"
        );
        assert!(!REPLACEMENTS.lock().unwrap().contains_key(id));
        let (starts, kills, writes) = attempt.effects();
        assert_eq!((starts, kills), (0, 0), "{case}");
        assert_eq!(writes, ["findAndModify"], "{case}: only the reservation");
        // The former owner's own reservation is still in place, unchanged.
        let mut after = rows(&fixture).await;
        let record = after.take_record(id).expect(case);
        assert_eq!(record.get_str("op_id").ok(), Some(lease.op_id.as_str()));
        assert_eq!(record.get_i64("op_fence").ok(), Some(fence));
        assert_eq!(
            record.get_str("owner_member").ok(),
            Some(lease.owner_member.as_str())
        );
        let restored = doc! {
            "$set": {"op_lease": &stored_lease},
            "$unset": {PUBLICATION_SESSION: ""},
        };
        sandboxes
            .update_one(doc! {"_id": id}, restored)
            .write_concern(WriteConcern::majority())
            .await
            .unwrap();
        assert_eq!(rows(&fixture).await, before, "{case}");
        eprintln!("{case} before start: {refused:?}; transactions 0, kills 0, writes {writes:?}");
    }
    let published = publish(&fixture.store, &fixture, fixture.receipt()).await;
    assert_eq!(published, Ok(Confirmed::Applied(())));
    fixture.database.drop().await.unwrap();
}

/// A same-process observer with the same custody sees a reservation whose
/// write is applied while its writer has not yet handled the reply. The
/// writer is registered as running before that write, so the observer
/// withholds: it ends no session, starts no transaction and writes nothing.
/// The writer then publishes.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn an_observer_never_ends_a_session_whose_reservation_reply_is_outstanding() {
    let fixture = executed().await;
    let id = fixture.receipt.parent.id.as_str();
    let (reached, at_reply) = oneshot::channel();
    let (release, released) = oneshot::channel();
    PAUSES
        .lock()
        .unwrap()
        .insert(id.to_owned(), (reached, released));
    let observer = observed(&fixture.database).await;
    let writer = publish(&fixture.store, &fixture, fixture.receipt());
    let observe = async {
        at_reply.await.unwrap();
        let visible = fixture
            .store
            .sandboxes
            .find_one(doc! {"_id": id})
            .await
            .unwrap()
            .unwrap();
        assert!(visible.contains_key(PUBLICATION_SESSION), "{visible:?}");
        let observed = observer.commit(&fixture).await;
        let effects = observer.effects();
        release.send(()).unwrap();
        (observed, effects)
    };
    let (published, (observed, (starts, kills, writes))) = tokio::join!(writer, observe);
    assert!(
        matches!(&observed, Err(SandboxStoreError::Unavailable(message))
            if message.contains("abort is unconfirmed")),
        "{observed:?}"
    );
    assert_eq!(
        (starts, kills),
        (0, 0),
        "{:?}",
        observer.sent.lock().unwrap()
    );
    assert!(writes.is_empty(), "{writes:?}");
    assert!(!PAUSES.lock().unwrap().contains_key(id));
    assert_eq!(published, Ok(Confirmed::Applied(())));
    let mut settled = rows(&fixture).await;
    assert_eq!(settled.take_record(id), None);
    eprintln!("observer during the reservation reply: {observed:?}; kills 0, transactions 0");
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn confirmed_create_clears_the_reservation_before_notifying() {
    let fixture = executed().await;
    let observer = observed(&fixture.database).await;
    let id = fixture.receipt.parent.id.as_str();
    let (reached, at_clear) = oneshot::channel();
    let (release, released) = oneshot::channel();
    assert!(CLEAR_PAUSES
        .lock()
        .unwrap()
        .insert(id.to_owned(), (reached, released))
        .is_none());

    let mut publication = observer.commit(&fixture);
    tokio::select! {
        result = &mut publication => panic!("publication finished before clearing: {result:?}"),
        reached = at_clear => reached.unwrap(),
    }
    let store = &observer.store;
    let committed = store
        .sandboxes
        .find_one(doc! {"_id": id})
        .read_concern(mongodb::options::ReadConcern::majority())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(committed.get_str("status").unwrap(), "active");
    assert!(committed.contains_key(PUBLICATION_SESSION));
    assert!(store.sandbox_admitted.notified().now_or_never().is_none());
    assert!(store.agent_admitted.notified().now_or_never().is_none());

    release.send(()).unwrap();
    assert_eq!(publication.await, Ok(Confirmed::Applied(())));
    assert!(store.sandbox_admitted.notified().now_or_never().is_some());
    assert!(store.agent_admitted.notified().now_or_never().is_some());
    let settled = store
        .sandboxes
        .find_one(doc! {"_id": id})
        .read_concern(mongodb::options::ReadConcern::majority())
        .await
        .unwrap()
        .unwrap();
    assert!(!settled.contains_key(PUBLICATION_SESSION));
    fixture.database.drop().await.unwrap();
}

/// A settled Create replays from a reopened store by reads alone after its
/// lease and original deadline have passed, with a record whose clear was
/// lost still on the parent: the identical receipt is Replayed and a changed
/// receipt at the same fence is Superseded. Nothing is started, written or
/// ended, and every row is unchanged.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn a_settled_create_replays_by_reads_alone_after_its_deadline() {
    let fixture = executed().await;
    let id = fixture.receipt.parent.id.as_str();
    assert_eq!(
        publish(&fixture.store, &fixture, fixture.receipt()).await,
        Ok(Confirmed::Applied(()))
    );
    // The stored lease and original deadline move before the server clock;
    // the receipt predicate never reads either.
    let past = now_ms() - 1_000;
    let owner = fixture.operation.lease.owner_member.clone();
    let stale = record(&fixture, doc! {"id": "returned-attempt"}, &owner);
    let aged = doc! {
        "op_lease.lease_until_ms": past,
        "op_lease.deadline_at_ms": past,
        PUBLICATION_SESSION: stale,
    };
    let written = fixture
        .store
        .sandboxes
        .update_one(doc! {"_id": id}, doc! {"$set": aged})
        .write_concern(WriteConcern::majority())
        .await
        .unwrap();
    assert_eq!(written.modified_count, 1);
    let before = rows(&fixture).await;
    let reopened = observed(&fixture.database).await;
    assert_eq!(reopened.commit(&fixture).await, Ok(Confirmed::Replayed(())));
    reopened.assert_reads_only();
    let mut changed = fixture.receipt();
    changed.resources.receipt.output_stream_id = uuid::Uuid::from_u128(2);
    assert_ne!(changed.resources, fixture.receipt.resources);
    let superseded = publish(&reopened.store, &fixture, changed).await;
    assert_eq!(superseded, Ok(Confirmed::Superseded));
    reopened.assert_reads_only();
    assert_eq!(rows(&fixture).await, before);
    eprintln!("settled replay after the deadline: Replayed, then Superseded; reads only");
    fixture.database.drop().await.unwrap();
}

#[path = "publication_readback_tests.rs"]
mod readback;
