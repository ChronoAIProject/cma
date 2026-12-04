use super::{
    fixture_binding, observation, Capture, IndexedCustody, MeasuredCapture, MANIFESTS, PROJECTIONS,
};
use crate::store::measured_capture::COLLECTION;
use mongodb::{
    bson::doc,
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
    Client, Database,
};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Arc, Mutex,
    },
    time::Duration,
};
use tokio::sync::{oneshot, Barrier};

struct Fixture {
    uri: String,
    database: Database,
    indexed: IndexedCustody,
    capture: MeasuredCapture,
}

impl Fixture {
    async fn new() -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
        let client = Client::with_uri_str(&uri).await.unwrap();
        let name = format!("measured_contention_{}", uuid::Uuid::new_v4().simple());
        let database = client.database(&name);
        for collection in [COLLECTION, PROJECTIONS, MANIFESTS] {
            database.create_collection(collection).await.unwrap();
        }
        let indexed = IndexedCustody::new(&database, "a".repeat(64)).unwrap();
        indexed.begin().await.unwrap();
        assert_eq!(indexed.advance().await.unwrap(), (0, true));
        assert_eq!(indexed.certify().await.unwrap().original_rows, 0);
        let capture = MeasuredCapture::new(&database).with_indexed(indexed.clone());
        Self {
            uri,
            database,
            indexed,
            capture,
        }
    }

    async fn peer(&self, options: ClientOptions) -> MeasuredCapture {
        let peer = Client::with_options(options).unwrap();
        let database = peer.database(self.database.name());
        database.run_command(doc! {"ping": 1}).await.unwrap();
        MeasuredCapture::new(&database)
            .with_indexed(IndexedCustody::new(&database, "a".repeat(64)).unwrap())
    }

    async fn assert_counts_and_drop(self, expected: u64) {
        assert_eq!(
            self.capture.rows.count_documents(doc! {}).await.unwrap(),
            expected
        );
        assert_eq!(
            self.indexed
                .projections
                .count_documents(doc! {})
                .await
                .unwrap(),
            expected
        );
        let mut snapshot = self
            .database
            .client()
            .start_session()
            .snapshot(true)
            .await
            .unwrap();
        let root = self
            .indexed
            .root(&mut snapshot, true)
            .await
            .unwrap_or_else(|_| panic!("generation root missing"));
        assert_eq!(root.rows, expected);
        drop(snapshot);
        self.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn concurrent_indexed_captures_converge_under_generation_root_contention() {
    const WRITERS: usize = 16;
    const SAMPLES: usize = 4;
    // The stress test checks convergence and exact-once effects. CI scheduling
    // can stretch the same transaction attempts without changing their result.
    const FIXTURE_DEADLINE: Duration = Duration::from_secs(30);
    let fixture = Fixture::new().await;
    let barrier = Arc::new(Barrier::new(WRITERS));
    let mut tasks = Vec::new();
    for worker in 0..WRITERS {
        let active = fixture
            .peer(ClientOptions::parse(&fixture.uri).await.unwrap())
            .await;
        let mut binding = fixture_binding(&format!("owner-{worker}"));
        binding.id = format!("binding-{worker}");
        binding.sandbox_id = format!("sbx_fixture_{worker}");
        binding.pvc_uid = format!("pvc-{worker}");
        binding.valid_from = 3500;
        binding.observed_at = 3800;
        let barrier = barrier.clone();
        tasks.push(tokio::spawn(async move {
            barrier.wait().await;
            for offset in 0..SAMPLES {
                let sample = observation(&binding, 3_600_000 + offset as u64 * 1000, 20.0);
                assert_eq!(
                    active
                        .capture_with_deadline(&sample, FIXTURE_DEADLINE)
                        .await
                        .unwrap(),
                    Capture::Inserted
                );
            }
            let last = observation(&binding, 3_600_000 + (SAMPLES - 1) as u64 * 1000, 20.0);
            assert_eq!(
                active
                    .capture_with_deadline(&last, FIXTURE_DEADLINE)
                    .await
                    .unwrap(),
                Capture::Replay
            );
        }));
    }
    for task in tasks {
        task.await.unwrap();
    }
    fixture
        .assert_counts_and_drop((WRITERS * SAMPLES) as u64)
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn indexed_capture_retries_from_a_fresh_snapshot_after_manifest_conflict() {
    let fixture = Fixture::new().await;
    let binding = fixture_binding("owner-a");
    let first = observation(&binding, 30_000, 20.0);
    let winner = observation(&binding, 31_000, 21.0);
    let stale = observation(&binding, 32_000, 22.0);
    assert_eq!(
        fixture.capture.capture(&first).await.unwrap(),
        Capture::Inserted
    );

    let (at_update, reached_update) = oneshot::channel();
    let (resume, wait_for_commit) = mpsc::channel();
    let pause = Mutex::new(Some((at_update, wait_for_commit)));
    let attempts = Arc::new(AtomicUsize::new(0));
    let observed_attempts = attempts.clone();
    let mut options = ClientOptions::parse(&fixture.uri).await.unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        let CommandEvent::Started(event) = event else {
            return;
        };
        if matches!(event.command.get_bool("startTransaction"), Ok(true)) {
            observed_attempts.fetch_add(1, Ordering::Relaxed);
        }
        if event.command_name == "update"
            && matches!(event.command.get_str("update"), Ok(MANIFESTS))
        {
            let gate = pause.lock().unwrap().take();
            if let Some((reached, wait)) = gate {
                // Both writers have read the same sealed series. Let the other
                // client commit before this client sends its first update.
                reached.send(()).unwrap();
                tokio::task::block_in_place(|| wait.recv_timeout(Duration::from_secs(10))).unwrap();
            }
        }
    }));
    let peer = fixture.peer(options).await;
    let stale_write = {
        let stale = stale.clone();
        let peer = peer.clone();
        tokio::spawn(async move { peer.capture(&stale).await })
    };
    tokio::time::timeout(Duration::from_secs(6), reached_update)
        .await
        .unwrap()
        .unwrap();
    let outcome = fixture.capture.capture(&winner).await;
    resume.send(()).unwrap();
    assert_eq!(outcome.unwrap(), Capture::Inserted);
    assert_eq!(stale_write.await.unwrap().unwrap(), Capture::Inserted);
    assert_eq!(attempts.load(Ordering::Relaxed), 2);
    assert_eq!(peer.capture(&stale).await.unwrap(), Capture::Replay);
    assert_eq!(peer.capture(&winner).await.unwrap(), Capture::Replay);
    fixture.assert_counts_and_drop(3).await;
}
