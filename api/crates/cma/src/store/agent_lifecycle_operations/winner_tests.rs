//! A duplicate that meets its winner before the winner's outcome is readable
//! waits for it: while the winning transaction is open, and while its commit
//! is not yet majority-visible.

use super::*;
use crate::store::released_runtimes::{LaneFence, MongoReleasedRuntimes};
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::store::warm_pools_v2::selection::SelectedPool;
use cma_core_store::agent_lifecycle_operations::winner::CREATE_ROUTE;
use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::released_runtime::{ReleasedLane, ReleasedLaneRecord};
use layer3_adapter::{ReleasedLaneRevisions, ReleasedRuntime};
use mongodb::bson::Document;

const KEY: &str = "duplicate-create";
const HOLD: Duration = Duration::from_millis(1_500);

/// While disabled, the server commits writes locally but no majority read sees them.
async fn majority_visibility(client: &mongodb::Client, held: bool) {
    client
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "disableSnapshotting",
            "mode": if held { "alwaysOn" } else { "off" },
        })
        .await
        .unwrap();
}

struct Fixture {
    client: mongodb::Client,
    database: Database,
    operations: MongoAgentLifecycleStore,
    owner: SubjectId,
    input: LifecycleInput,
    release: ReleasedRuntime,
    lane: ReleasedLane,
}

/// A store whose creates run the admission transaction against a released lane.
async fn fixture() -> Fixture {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").expect("disposable replica set");
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let name = format!("cma_winner_fixture_{}", uuid::Uuid::new_v4().simple());
    let database = client.database(&name);
    let mut operations = MongoAgentLifecycleStore::open(&database).await.unwrap();
    let lanes = MongoReleasedRuntimes::open(&database, "winner-test");
    let lane = ReleasedLane::Agent;
    let image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let active = lanes
        .bootstrap(ReleasedLaneRecord::bootstrap(lane, image, &now_rfc3339()).unwrap())
        .await
        .unwrap();
    let release = ReleasedRuntime {
        revision: active.revision,
        agent: active.active.image,
        machine: None,
        lane_revisions: Some(ReleasedLaneRevisions {
            agent: active.active.revision,
            machine: None,
        }),
    };
    operations.released_lanes = Some(lanes);
    let input = LifecycleInput {
        behavior: Default::default(),
        managed_agent_instructions: None,
        setup_message: None,
        request: serde_json::from_value(
            serde_json::json!({"name":"Fixture lifecycle", "desktop": true}),
        )
        .unwrap(),
        resolved_image: Some(release.agent.clone()),
        capacity: None,
        sandbox_availability: Default::default(),
        capabilities: vec![Capability::UseOwnSandboxes],
        actor: None,
    };
    Fixture {
        client,
        database,
        operations,
        owner: SubjectId::new("owner"),
        input,
        release,
        lane,
    }
}

/// The record a create of `KEY` inserts, written by a transaction left open.
/// A winner admitted against the released lane holds the lane fence first.
async fn open_winner(fixture: &Fixture, fenced: bool) -> (LifecycleRecord, mongodb::ClientSession) {
    let scope = DeterministicKeyTree::ingress_scope_key(fixture.owner.as_str(), CREATE_ROUTE, KEY);
    let record = LifecycleRecord::for_admission(
        scope[..32].to_owned(),
        &fixture.owner,
        KEY,
        scope,
        fixture.input.clone(),
    )
    .unwrap();
    let mut session = fixture.client.start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    if fenced {
        let lanes = fixture.operations.released_lanes.as_ref().unwrap();
        let fence = lanes.fence_snapshot(&fixture.release, fixture.lane, &mut session);
        assert_eq!(fence.await.unwrap(), LaneFence::Active);
    }
    let insert = fixture.operations.operations.insert_one(&record);
    insert.session(&mut session).await.unwrap();
    (record, session)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn duplicate_waits_for_a_winner_whose_transaction_is_still_open() {
    let fixture = fixture().await;
    let (winner, mut session) = open_winner(&fixture, true).await;
    let commit = tokio::spawn(async move {
        tokio::time::sleep(HOLD).await;
        session.commit_guarded().await.unwrap();
    });
    let started = std::time::Instant::now();
    let duplicate = fixture
        .operations
        .create_with_submission(
            &fixture.owner,
            KEY,
            fixture.input.clone(),
            None,
            Some((&fixture.release, fixture.lane)),
        )
        .await;
    let waited = started.elapsed();
    commit.await.unwrap();
    fixture.database.drop().await.unwrap();

    let Ok(CreateResult::Existing(existing)) = duplicate else {
        panic!("the duplicate must wait for the open winner and return it")
    };
    assert_eq!(existing.id, winner.id);
    assert!(
        waited >= HOLD / 2,
        "the duplicate answered before the winner committed"
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn duplicate_creates_the_operation_when_the_open_winner_aborts() {
    let fixture = fixture().await;
    let (winner, mut session) = open_winner(&fixture, true).await;
    let abort = tokio::spawn(async move {
        tokio::time::sleep(HOLD).await;
        session.abort_guarded().await.unwrap();
    });
    let duplicate = fixture
        .operations
        .create_with_submission(
            &fixture.owner,
            KEY,
            fixture.input.clone(),
            None,
            Some((&fixture.release, fixture.lane)),
        )
        .await;
    abort.await.unwrap();
    let stored = fixture.database.collection::<Document>(COLLECTION);
    let rows = stored.count_documents(doc! {"key": KEY}).await.unwrap();
    fixture.database.drop().await.unwrap();

    let Ok(CreateResult::Created(created)) = duplicate else {
        panic!("the duplicate must create the operation its aborted winner left unwritten")
    };
    assert_eq!(created, winner.id);
    assert_eq!(rows, 1);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn duplicate_on_a_selected_pool_waits_for_its_open_winner() {
    let mut fixture = fixture().await;
    let capacity = layer3_adapter::SandboxCapacity {
        cpu_millis: 1000,
        memory_mib: 2048,
    };
    let (pool, row) = SelectedPool::fixture(&fixture.release.agent, capacity);
    let releases = cma_service_migrations::warm_pool_v2::LANE_RELEASES;
    let releases = fixture.database.collection::<Document>(releases);
    releases.insert_one(row).await.unwrap();
    fixture.input.capacity = Some(capacity);
    // A selected pool is only read in the transaction: the insert is where they meet.
    let (winner, mut session) = open_winner(&fixture, false).await;
    let commit = tokio::spawn(async move {
        tokio::time::sleep(HOLD).await;
        session.commit_guarded().await.unwrap();
    });
    let mut admission = LifecycleAdmission::from(fixture.input.clone());
    admission.selection = Some(pool);
    let started = std::time::Instant::now();
    let duplicate = fixture
        .operations
        .create_with_submission(&fixture.owner, KEY, admission, None, None)
        .await;
    let waited = started.elapsed();
    commit.await.unwrap();
    fixture.database.drop().await.unwrap();

    let Ok(CreateResult::Existing(existing)) = duplicate else {
        panic!("the duplicate must wait for the open winner and return it")
    };
    assert_eq!(existing.id, winner.id);
    assert!(
        waited >= HOLD / 2,
        "the duplicate answered before the winner committed"
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn duplicate_waits_for_a_winner_that_is_not_yet_majority_visible() {
    let Fixture {
        client,
        database,
        operations,
        owner,
        input,
        release,
        lane,
    } = fixture().await;

    majority_visibility(&client, true).await;
    // The winner commits locally and then waits for its majority acknowledgement.
    let winner = tokio::spawn({
        let (operations, owner, input, release) = (
            operations.clone(),
            owner.clone(),
            input.clone(),
            release.clone(),
        );
        async move {
            operations
                .create_with_submission(&owner, KEY, input, None, Some((&release, lane)))
                .await
        }
    });
    let local = database.collection::<Document>(COLLECTION);
    let mut committed = false;
    for _ in 0..200 {
        committed = local.find_one(doc! {"key": KEY}).await.unwrap().is_some();
        if committed {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let lift = tokio::spawn({
        let (client, database) = (client.clone(), database.clone());
        async move {
            tokio::time::sleep(HOLD).await;
            majority_visibility(&client, false).await;
            // One more write moves the majority point past the winner.
            let nudge = database.collection::<Document>("winner_fixture_nudge");
            nudge.insert_one(doc! {}).await.unwrap();
        }
    });
    let duplicate = operations
        .create_with_submission(&owner, KEY, input, None, Some((&release, lane)))
        .await;
    lift.await.unwrap();
    let winner = winner.await.unwrap();
    database.drop().await.unwrap();

    assert!(committed, "the winner never committed locally");
    let Ok(CreateResult::Created(won)) = winner else {
        panic!("the first insert must create the operation")
    };
    let Ok(CreateResult::Existing(existing)) = duplicate else {
        panic!("the duplicate must wait for the winner and return it")
    };
    assert_eq!(existing.id, won);
}
