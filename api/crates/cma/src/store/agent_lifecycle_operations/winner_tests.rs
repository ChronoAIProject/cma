//! A duplicate that meets its winner before the winner is majority-visible
//! waits for it and returns it.

use super::*;
use crate::store::released_runtimes::MongoReleasedRuntimes;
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

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn duplicate_waits_for_a_winner_that_is_not_yet_majority_visible() {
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
    let owner = SubjectId::new("owner");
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
