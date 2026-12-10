//! Qualification promotion advances a frozen lane in one fenced transition.
use std::time::Duration;

use futures_util::TryStreamExt as _;
use layer2_core::released_runtime::{ReleasedLane, ReleasedLaneRecord};
use layer2_core::sandbox::SandboxStoreError;
use layer3_adapter::{PinnedReleasedRuntime, ReleasedRuntimeSource as _};
use mongodb::bson::{doc, DateTime, Document};

use super::super::{
    BootWriter, MongoReleasedRuntimes, StoreReleasedRuntime, TransitionDocument, COLLECTION,
};
use super::{image, lanes};
use crate::runtime_pointer::operator::promote::{promote, promote_when_settled, PromotionRefusal};
use crate::runtime_pointer::operator::set_following;

const DEPLOYMENT: &str = "deployment-a";

/// One Agent Manager replica of the writer cohort `fence_operator` checks: a ready boot
/// writer that is also a live member, with the row `register_member` writes.
async fn ready_member(database: &mongodb::Database, lanes: &MongoReleasedRuntimes) -> BootWriter {
    let writer = BootWriter {
        incarnation: uuid::Uuid::new_v4(),
        pod_uid: uuid::Uuid::new_v4(),
        build_digest: format!("sha256:{}", "a".repeat(64)),
    };
    lanes.publish_boot(&writer).await.unwrap();
    lanes.renew_writer(&writer, true).await.unwrap();
    let instance = writer.incarnation.to_string();
    database
        .collection::<Document>(crate::store::agent_ownership::MEMBERS)
        .insert_one(doc! {
            "_id": &instance, "document_schema_version": 1_i64,
            "protocol": i64::from(layer2_core::agent_ownership::PROTOCOL_VERSION),
            "relay_address": format!("http://{instance}.example:8080"),
            "draining": false, "owned_agents": 0_i64,
            "max_owned_agents": i64::from(layer2_core::agent_ownership::DEFAULT_MAX_OWNED_AGENTS),
            "expires_at": DateTime::from_millis(DateTime::now().timestamp_millis() + 60_000),
        })
        .await
        .unwrap();
    writer
}

/// Age the writer's readiness past the release settle window, as a long-running replica's is.
async fn settle(database: &mongodb::Database, writer: &BootWriter) {
    let mut fields = doc! {};
    fields.insert(
        format!("writers.{}.ready_since", writer.incarnation),
        DateTime::from_millis(DateTime::now().timestamp_millis() - 180_000),
    );
    let settled = database
        .collection::<Document>(COLLECTION)
        .update_one(
            doc! {"_id": format!("{DEPLOYMENT}:writers")},
            doc! {"$set": fields},
        )
        .await
        .unwrap();
    assert_eq!(settled.matched_count, 1);
}

async fn promotion_history(lanes: &MongoReleasedRuntimes) -> Vec<String> {
    let rows: Vec<TransitionDocument> = lanes
        .transitions
        .find(doc! {"deployment": DEPLOYMENT})
        .sort(doc! {"transition.to_revision": 1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    rows.into_iter()
        .map(|row| row.transition.to_image)
        .collect()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn an_operator_promotes_a_frozen_lane_through_one_fenced_transition() {
    let (client, name, lanes) = lanes().await;
    let database = client.database(&name);
    let bootstrap = ReleasedLaneRecord::bootstrap(ReleasedLane::Agent, image('a'), "t0").unwrap();
    lanes.bootstrap(bootstrap).await.unwrap();
    let pin = PinnedReleasedRuntime::new(image('a'), None).snapshot();
    let release = StoreReleasedRuntime::open(&database, DEPLOYMENT, pin, true)
        .await
        .unwrap()
        .unwrap();
    let before = lanes.load(ReleasedLane::Agent).await.unwrap().unwrap();
    assert!(before.frozen);
    let target = image('b');

    // A replica that is ready but has not settled refuses the decision, and the aborted
    // transaction leaves the lane as it was.
    let writer = ready_member(&database, &lanes).await;
    assert!(matches!(
        promote(&lanes, ReleasedLane::Agent, &target).await,
        Err(PromotionRefusal::Store(SandboxStoreError::Conflict))
    ));
    assert_eq!(
        lanes.load(ReleasedLane::Agent).await.unwrap(),
        Some(before.clone())
    );
    settle(&database, &writer).await;

    let changed = release.changed();
    let armed = changed.notified();
    tokio::pin!(armed);
    armed.as_mut().enable();
    let released = promote(&lanes, ReleasedLane::Agent, &target).await.unwrap();
    assert_eq!(released.active.image, target);
    assert_eq!(released.active.revision, before.active.revision + 1);
    assert!(released.frozen);
    assert!(released.candidate.is_none());
    assert_eq!(
        lanes.load(ReleasedLane::Agent).await.unwrap(),
        Some(released.clone())
    );
    assert_eq!(
        promotion_history(&lanes).await,
        std::slice::from_ref(&target)
    );

    // A member's next refresh publishes the release and wakes the lanes armed before it.
    assert_eq!(release.refresh().await.unwrap().agent, target);
    assert!(tokio::time::timeout(Duration::from_millis(50), armed)
        .await
        .is_ok());

    // A retried command converges without another transition.
    assert_eq!(
        promote(&lanes, ReleasedLane::Agent, &target).await.unwrap(),
        released
    );
    assert_eq!(promotion_history(&lanes).await.len(), 1);

    // An unpinned image and a following lane are refused before any write.
    assert!(matches!(
        promote(&lanes, ReleasedLane::Agent, "agent:latest").await,
        Err(PromotionRefusal::Unpinned)
    ));
    set_following(&lanes, true).await.unwrap();
    assert!(matches!(
        promote(&lanes, ReleasedLane::Agent, &image('c')).await,
        Err(PromotionRefusal::Following(ReleasedLane::Agent))
    ));
    assert_eq!(
        lanes
            .load(ReleasedLane::Agent)
            .await
            .unwrap()
            .unwrap()
            .active
            .image,
        target
    );
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn operator_command_waits_for_unsettled_writer_cohort_to_settle() {
    let (client, name, lanes) = lanes().await;
    let database = client.database(&name);
    let bootstrap = ReleasedLaneRecord::bootstrap(ReleasedLane::Agent, image('a'), "t0").unwrap();
    lanes.bootstrap(bootstrap).await.unwrap();
    let before = lanes.load(ReleasedLane::Agent).await.unwrap().unwrap();
    let target = image('b');

    let writer = ready_member(&database, &lanes).await;
    assert!(matches!(
        promote_when_settled(&lanes, ReleasedLane::Agent, &target, Duration::ZERO).await,
        Err(PromotionRefusal::Store(SandboxStoreError::Conflict))
    ));
    assert_eq!(
        lanes.load(ReleasedLane::Agent).await.unwrap(),
        Some(before.clone())
    );

    let settle_db = database.clone();
    let settle_writer = writer.clone();
    let settler = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        settle(&settle_db, &settle_writer).await;
    });
    let released =
        promote_when_settled(&lanes, ReleasedLane::Agent, &target, Duration::from_secs(5))
            .await
            .unwrap();
    settler.await.unwrap();

    assert_eq!(released.active.image, target);
    assert_eq!(released.active.revision, before.active.revision + 1);
    assert!(released.frozen);
    assert!(released.candidate.is_none());
    assert_eq!(
        promotion_history(&lanes).await,
        std::slice::from_ref(&target)
    );

    // Non-conflict refusals still fail immediately without waiting.
    set_following(&lanes, true).await.unwrap();
    assert!(matches!(
        promote_when_settled(
            &lanes,
            ReleasedLane::Agent,
            &image('c'),
            Duration::from_secs(5)
        )
        .await,
        Err(PromotionRefusal::Following(ReleasedLane::Agent))
    ));
    database.drop().await.unwrap();
}
