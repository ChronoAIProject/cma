use super::*;
use crate::sandbox_usage_export::completeness_contract::Statement;
use crate::store::{
    billing_authority::{format_v1, usage_writer},
    sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome},
    settings::SETTINGS,
};
use futures_util::TryStreamExt;
use layer2_core::{
    sandbox::{SandboxStatus, TypedFailure},
    sandbox_usage::{observe_capture_checkpoint, SandboxUsage},
};
use serde_json::Value;

#[path = "source_continuity.rs"]
mod continuity;
#[path = "retirement_continuity.rs"]
mod retirement;
#[path = "running_completeness.rs"]
mod running_completeness;
#[path = "warm_pool_lifecycle.rs"]
mod warm_pool_lifecycle;

const FIXTURE_OWNER: &str = "c4769f04-e513-4ad6-b7d1-fac36c595697";
const THREE_MINUTES: &str = "2026-09-05T00:03:00Z";

async fn allocated_fixture() -> Fixture {
    let mut fixture = Fixture::new(true).await;
    promote_allocated_fixture(&fixture.client, &fixture.db).await;
    fixture.store = fixture
        .store
        .with_usage_capture(Some(config()))
        .await
        .unwrap();
    fixture
}

async fn promote_allocated_fixture(client: &Client, database: &Database) {
    database
        .collection::<Document>(SETTINGS)
        .insert_many(
            format_v1::proposed_documents()
                .into_iter()
                .chain([usage_writer::preparation()]),
        )
        .await
        .unwrap();
    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    usage_writer::promote(database, &mut session, &"a".repeat(64), &"b".repeat(64))
        .await
        .unwrap();
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
}

impl MongoSandboxStore {
    pub(crate) async fn with_allocated_rehearsal_capture(self) -> Self {
        let database = self.client.database(&self.sandboxes.namespace().db);
        Fixture::prepare_database(&database).await;
        promote_allocated_fixture(&self.client, &database).await;
        self.with_usage_capture(Some(config())).await.unwrap()
    }
}

async fn record_source(
    fixture: &Fixture,
    sandbox: &Sandbox,
    previous: Option<&SandboxUsage>,
    seq: u64,
    at: &str,
) -> SandboxUsage {
    let state = retain_source(fixture, sandbox, previous, seq, at).await;
    assert!(fixture
        .capture()
        .project_one(&source_id(sandbox, state.revision), now())
        .await
        .unwrap());
    state
}

async fn retain_source(
    fixture: &Fixture,
    sandbox: &Sandbox,
    previous: Option<&SandboxUsage>,
    seq: u64,
    at: &str,
) -> SandboxUsage {
    let (state, event) = observe_capture_checkpoint(previous, sandbox, seq, at)
        .unwrap()
        .unwrap();
    let mut session = fixture.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let capture = fixture.capture();
    let prior = previous.map(|state| match state.status.as_str() {
        "provisioning" => SandboxStatus::Provisioning,
        "active" => SandboxStatus::Active,
        "failed" => SandboxStatus::Failed,
        "pausing" => SandboxStatus::Pausing,
        "paused" => SandboxStatus::Paused,
        "reviving" => SandboxStatus::Reviving,
        "retiring" => SandboxStatus::Retiring,
        status => panic!("unexpected fixture status {status}"),
    });
    if let Err(error) = capture
        .record(&mut session, &state, &event, sandbox, prior)
        .await
    {
        use crate::store::sandbox_events::TransactionEventError::{Domain, Driver};
        match error {
            Domain(error) => panic!("record fixture capture: {error}"),
            Driver(error) => panic!("record fixture capture: {error}"),
        }
    }
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
    state
}

async fn provisioning_parent(fixture: &Fixture) -> Sandbox {
    let mut parent = sandbox(&layer2_core::SandboxId::generate().to_string());
    parent.owner = layer2_core::SubjectId::new(FIXTURE_OWNER);
    parent.status = SandboxStatus::Provisioning;
    parent.created_at = NOW.into();
    parent.updated_at = NOW.into();
    parent.last_activity_at = NOW.into();
    fixture.store.create_sandbox(parent.clone()).await.unwrap();
    parent
}

fn source_revisions(event: &Value) -> Vec<u64> {
    assert_eq!(event["schema_version"], 2);
    event["source_refs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|reference| {
            assert_eq!(reference["part"], "0");
            reference["revision"].as_str().unwrap().parse().unwrap()
        })
        .collect()
}

async fn allocated_events(fixture: &Fixture, parent: &Sandbox) -> Vec<Value> {
    events(fixture, parent.id.as_str())
        .await
        .into_iter()
        .map(|event| serde_json::from_slice(&event.payload).unwrap())
        .collect()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn allocated_source_continuity_after_create_timeout() {
    let fixture = allocated_fixture().await;
    let mut parent = provisioning_parent(&fixture).await;
    let mut source = record_source(&fixture, &parent, None, 1, NOW).await;
    source = record_source(&fixture, &parent, Some(&source), 1, MINUTE).await;
    parent
        .transition(
            SandboxStatus::Failed,
            MINUTE.into(),
            Some(TypedFailure {
                class: "sandbox_create_timeout".into(),
                detail: "fixture deadline elapsed".into(),
            }),
        )
        .unwrap();
    source = record_source(&fixture, &parent, Some(&source), 2, MINUTE).await;
    parent.revision += 1;
    source = record_source(&fixture, &parent, Some(&source), 2, MINUTE).await;
    parent.revision += 1;
    source = record_source(&fixture, &parent, Some(&source), 2, MINUTE).await;
    source = record_source(&fixture, &parent, Some(&source), 2, TWO_MINUTES).await;
    parent
        .transition(SandboxStatus::Retiring, THREE_MINUTES.into(), None)
        .unwrap();
    source = record_source(&fixture, &parent, Some(&source), 3, THREE_MINUTES).await;
    parent
        .transition(SandboxStatus::Retired, THREE_MINUTES.into(), None)
        .unwrap();
    let terminal = record_source(&fixture, &parent, Some(&source), 4, THREE_MINUTES).await;
    let frozen = events(&fixture, parent.id.as_str()).await;
    let events = allocated_events(&fixture, &parent).await;
    let revisions: Vec<_> = events.iter().map(source_revisions).collect();
    let fact_counts: Vec<_> = events
        .iter()
        .skip(1)
        .map(|event| event["facts"].as_array().unwrap().len())
        .collect();
    fixture.db.drop().await.unwrap();
    assert_eq!(terminal.revision, 8);
    assert_eq!(terminal.totals, Default::default());
    assert_eq!(fact_counts, [1, 1, 1]);
    assert_eq!(revisions, [vec![1], vec![2], vec![3, 4, 5, 6], vec![7]]);
    continuity::write_allocated_fixture("several-empty-revisions", &frozen, &[]);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn allocated_source_continuity_after_pool_open_pause_and_resume() {
    let mut fixture = allocated_fixture().await;
    let mut parent = provisioning_parent(&fixture).await;
    let mut source = record_source(&fixture, &parent, None, 1, NOW).await;
    // Begin at the metering boundary with a successfully adopted pool runtime.
    parent.runtime = Some(RuntimeBinding {
        runtime_id: "pool-runtime-fixture".into(),
        runtime_version: "image-fixture".into(),
        bound_at: NOW.into(),
        boot_id: None,
        provision_generation: Some(1),
    });
    parent.lifecycle.runtime_generation_high_water = 1;
    parent.lifecycle.home = Some(continuity::retained_home(&parent.id));
    parent
        .transition(SandboxStatus::Active, NOW.into(), None)
        .unwrap();
    source = record_source(&fixture, &parent, Some(&source), 2, NOW).await;
    assert_eq!(allocated_events(&fixture, &parent).await.len(), 1);

    let mut enabled = config();
    enabled.completeness_enabled = true;
    let restarted_client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    fixture.client = restarted_client;
    fixture.db = fixture.client.database(fixture.db.name());
    fixture.store = MongoSandboxStore::open(&fixture.client, fixture.db.name())
        .await
        .unwrap()
        .with_usage_capture(Some(enabled))
        .await
        .unwrap();
    parent
        .transition(SandboxStatus::Pausing, MINUTE.into(), None)
        .unwrap();
    source = record_source(&fixture, &parent, Some(&source), 3, MINUTE).await;
    parent.runtime = None;
    parent
        .transition(SandboxStatus::Paused, MINUTE.into(), None)
        .unwrap();
    source = record_source(&fixture, &parent, Some(&source), 4, MINUTE).await;
    parent
        .transition(SandboxStatus::Reviving, TWO_MINUTES.into(), None)
        .unwrap();
    source = record_source(&fixture, &parent, Some(&source), 5, TWO_MINUTES).await;

    parent.runtime = Some(RuntimeBinding {
        runtime_id: "resumed-runtime-fixture".into(),
        runtime_version: "image-fixture".into(),
        bound_at: TWO_MINUTES.into(),
        boot_id: None,
        provision_generation: Some(2),
    });
    parent.lifecycle.runtime_generation_high_water = 2;
    parent
        .transition(SandboxStatus::Active, TWO_MINUTES.into(), None)
        .unwrap();
    source = record_source(&fixture, &parent, Some(&source), 6, TWO_MINUTES).await;
    assert_eq!(allocated_events(&fixture, &parent).await.len(), 3);
    let running = record_source(&fixture, &parent, Some(&source), 6, THREE_MINUTES).await;
    parent
        .transition(SandboxStatus::Retiring, THREE_MINUTES.into(), None)
        .unwrap();
    source = record_source(&fixture, &parent, Some(&running), 7, THREE_MINUTES).await;
    parent.runtime = None;
    parent.lifecycle.home.as_mut().unwrap().released = true;
    parent
        .transition(SandboxStatus::Retired, THREE_MINUTES.into(), None)
        .unwrap();
    let terminal = record_source(&fixture, &parent, Some(&source), 8, THREE_MINUTES).await;

    let frozen = events(&fixture, parent.id.as_str()).await;
    let wire = allocated_events(&fixture, &parent).await;
    assert_eq!(
        wire.iter().map(source_revisions).collect::<Vec<_>>(),
        [vec![1], vec![2, 3], vec![4, 5], vec![6, 7]]
    );
    assert_eq!(terminal.revision, 9);
    assert_eq!(terminal.totals.uptime_seconds, 120);
    let capture = fixture.capture();
    let statements = continuity::allocated_statements(&capture, &frozen[0].stream_id).await;
    assert_eq!(statements.len(), 3);
    for ((statement, _), (usage, revision)) in
        statements.iter().zip(wire[1..].iter().zip([3, 5, 7]))
    {
        assert_eq!(statement.timeline.len(), 1);
        assert_eq!(statement.timeline[0].source_revision.0, revision);
        assert_eq!(statement.capture_revision.0, 9);
        assert_eq!(statement.capture_revision, statement.projected_revision);
        assert!(!statement.contributions.is_empty());
        assert!(statement
            .contributions
            .iter()
            .all(|entry| entry.binding_revisions == [statement.timeline[0].source_revision]));
        assert_eq!(
            statement.timeline[0].source_digest,
            usage["source_digest"].as_str().unwrap()
        );
    }
    let paused = &wire[2]["facts"][0];
    assert_eq!(paused["lifecycle_state"], "paused");
    assert_eq!(paused["audit_time"]["paused_ms"], "60000");
    assert_eq!(paused["audit_time"]["compute_uptime_ms"], "0");
    assert_eq!(paused["audit_time"]["retained_home_ms"], "60000");
    assert_eq!(
        wire[3]["facts"][0]["audit_time"]["compute_uptime_ms"],
        "60000"
    );
    continuity::write_allocated_fixture("warm-pool-opening", &frozen[..2], &[]);
    continuity::write_allocated_fixture("pause-resume", &frozen, &statements);
    fixture.db.drop().await.unwrap();
}

async fn events(fixture: &Fixture, sandbox: &str) -> Vec<FrozenUsageEvent> {
    events_from_database(&fixture.db, sandbox).await
}

async fn events_from_database(database: &Database, sandbox: &str) -> Vec<FrozenUsageEvent> {
    let rows: Vec<Document> = database
        .collection(OUTBOX)
        .find(doc! {"sandbox_id":sandbox})
        .sort(doc! {"sequence":1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    rows.iter()
        .map(|row| FrozenUsageEvent::read(row).unwrap())
        .collect()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn allocated_writer_preserves_v1_bytes_and_continues_the_chain_with_v2() {
    let fixture = Fixture::new(true).await;
    let parent = fixture.parent("mixed-version-owner").await;
    let capture = fixture.capture();
    let created = source_id(&parent, 1);
    assert!(capture.project_one(&created, now()).await.unwrap());
    let before = events(&fixture, parent.id.as_str()).await;
    assert_eq!(before.len(), 2);
    let original = capture
        .collection(CAPTURES)
        .find_one(doc! {"_id":&created})
        .await
        .unwrap()
        .unwrap();
    let source = super::super::project::read_capture(&original).unwrap();
    let digest = records::hash(&serde_json::to_vec(&source).unwrap());
    assert_eq!(original.get_str("source_digest").unwrap(), digest);

    fixture
        .db
        .collection::<Document>(SETTINGS)
        .insert_many(
            format_v1::proposed_documents()
                .into_iter()
                .chain([usage_writer::preparation()]),
        )
        .await
        .unwrap();
    let prepare_reader = CaptureStore::open(&fixture.client, fixture.db.name(), config())
        .await
        .unwrap();
    assert_eq!(prepare_reader.allocated_destination(), None);
    let mut session = fixture.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    usage_writer::promote(&fixture.db, &mut session, &"a".repeat(64), &"b".repeat(64))
        .await
        .unwrap();
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
    let mut enabled = config();
    enabled.completeness_enabled = true;
    let store = fixture
        .store
        .clone()
        .with_usage_capture(Some(enabled))
        .await
        .unwrap();
    let promoted_reader = store.usage_capture.clone().unwrap();
    assert!(promoted_reader.allocated_destination().is_some());
    store
        .checkpoint_usage_one(parent.id.as_str(), MINUTE)
        .await
        .unwrap();
    let checkpoint = source_id(&parent, 2);
    assert!(promoted_reader
        .project_one(&checkpoint, now())
        .await
        .unwrap());
    assert!(!promoted_reader
        .project_one(&created, now() + 1)
        .await
        .unwrap());
    let after = events(&fixture, parent.id.as_str()).await;
    assert_eq!(after.len(), before.len() + 1);
    for (old, retained) in before.iter().zip(&after) {
        assert_eq!(old.payload, retained.payload);
        assert_eq!(old.digest, retained.digest);
    }
    let new = &after[2];
    let value: Value = serde_json::from_slice(&new.payload).unwrap();
    assert_eq!(value["schema_version"], 2);
    assert_eq!(value["previous_event_digest"], before[1].digest);
    assert_eq!(value["facts"][0]["lifecycle_state"], "active");
    assert_eq!(value["facts"][0]["audit_time"]["paused_ms"], "0");
    assert_eq!(
        capture
            .collection(CAPTURES)
            .find_one(doc! {"_id":created})
            .await
            .unwrap()
            .unwrap(),
        original
    );

    // A new stream can commit an opening without fabricating a zero-duration fact.
    let mut promoted_fixture = fixture;
    promoted_fixture.store = store;
    let born = promoted_fixture.parent("v2-only-owner").await;
    let born_id = source_id(&born, 1);
    assert!(promoted_reader.project_one(&born_id, now()).await.unwrap());
    assert_eq!(events(&promoted_fixture, born.id.as_str()).await.len(), 1);
    let midpoint = "2026-09-05T00:00:30Z";
    promoted_fixture
        .store
        .checkpoint_usage_one(born.id.as_str(), midpoint)
        .await
        .unwrap();
    assert!(promoted_reader
        .project_one(&source_id(&born, 2), now())
        .await
        .unwrap());
    let born_events = events(&promoted_fixture, born.id.as_str()).await;
    assert_eq!(born_events.len(), 2);
    let first: Value = serde_json::from_slice(&born_events[0].payload).unwrap();
    assert_eq!(first["schema_version"], 2);
    assert_eq!(first["kind"], "stream_open");

    let mut renamed = born.clone();
    renamed.name = "same-second-rename".into();
    renamed.revision += 1;
    renamed.updated_at = midpoint.into();
    promoted_fixture
        .store
        .save_sandbox(born.revision, renamed)
        .await
        .unwrap();
    assert!(promoted_reader
        .project_one(&source_id(&born, 3), now())
        .await
        .unwrap());
    assert_eq!(events(&promoted_fixture, born.id.as_str()).await.len(), 2);
    promoted_fixture
        .store
        .checkpoint_usage_one(born.id.as_str(), MINUTE)
        .await
        .unwrap();
    assert!(promoted_reader
        .project_one(&source_id(&born, 4), now())
        .await
        .unwrap());
    let after_rename = allocated_events(&promoted_fixture, &born).await;
    assert_eq!(after_rename.len(), 3);
    assert_eq!(source_revisions(&after_rename[2]), [3, 4]);
    assert!(promoted_reader
        .backfill_completeness(&born_events[0].stream_id)
        .await
        .unwrap());
    let pending = promoted_reader
        .completeness_delivery_page("")
        .await
        .unwrap();
    assert_eq!(pending.len(), 1);
    let attempt = promoted_reader
        .claim_completeness(&pending[0], &"a".repeat(64))
        .await
        .unwrap()
        .unwrap();
    let statement = crate::sandbox_usage_export::completeness_contract::Statement::from_value(
        serde_json::from_slice(&attempt.payload).unwrap(),
    )
    .unwrap();
    assert_eq!(statement.capture_revision.0, 4);
    assert_eq!(statement.timeline.len(), 2);
    assert_eq!(
        statement.timeline[0].interval.end_ms,
        statement.timeline[1].interval.start_ms
    );
    promoted_fixture.db.drop().await.unwrap();
}
