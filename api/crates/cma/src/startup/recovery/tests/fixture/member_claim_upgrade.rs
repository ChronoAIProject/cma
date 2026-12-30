use std::time::{Duration, Instant};

use cma_service_migrations::atomic_lifecycle;
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, serialize_to_vec, Document},
    Database, IndexModel,
};

use super::super::mongo::{ChildListener, http, until_ready_with_budget};
use super::Fixture;
use crate::{startup::recovery::mongo_regressions, store::migrations::startup_schema};

const PRE_CAND13_CHECKSUM: &str =
    "afa68e4d05e0ec9a8ff055d37221b95dd2898870746acddd01ed38bb1f30cea1";

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn member_claim_index_upgrades_original_receipt_and_am_reaches_ready() {
    let fixture = Box::pin(Fixture::start_with_schema(0, false, true)).await;
    let ledger = fixture.db.collection::<Document>(atomic_lifecycle::LEDGER);
    let completion_id = doc! {"_id": format!("completed:{}", startup_schema::ID)};
    let original = ledger
        .find_one(completion_id.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(original.get_str("checksum").unwrap(), PRE_CAND13_CHECKSUM);
    let original_bytes = serialize_to_vec(&original).unwrap();
    let attempt_id = doc! {"_id": original.get_str("attempt").unwrap()};
    let attempt = ledger.find_one(attempt_id.clone()).await.unwrap().unwrap();
    let attempt_bytes = serialize_to_vec(&attempt).unwrap();
    assert!(member_claim_indexes(&fixture.db).await.is_empty());

    for expected in ["prepared", "already_completed"] {
        let outcome = Box::pin(startup_schema::apply_fixture(
            &fixture.migration_db,
            true,
            false,
        ))
        .await
        .unwrap();
        assert_eq!(outcome["outcome"], expected);
        let completion = ledger
            .find_one(completion_id.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(serialize_to_vec(&completion).unwrap(), original_bytes);
        let attempt = ledger.find_one(attempt_id.clone()).await.unwrap().unwrap();
        assert_eq!(serialize_to_vec(&attempt).unwrap(), attempt_bytes);

        let indexes = member_claim_indexes(&fixture.db).await;
        assert_eq!(indexes.len(), 1);
        let keys = doc! {"op_lease.holder": 1, "status": 1, "shard_id": 1, "created_at": 1};
        assert!(indexes[0].keys.iter().eq(keys.iter()));
        let options = indexes[0].options.as_ref().unwrap();
        assert_eq!(
            options.partial_filter_expression,
            Some(doc! {"op_lease.member_bound": true}),
        );
        assert!(!options.unique.unwrap_or(false));
    }
    let followup = doc! {
        "kind": "attempt",
        "migration": startup_schema::ID,
        "outcome": "completed",
        "fence": {"$gt": original.get_i64("fence").unwrap()},
    };
    assert_eq!(ledger.count_documents(followup).await.unwrap(), 1);

    let (address, provider) = mongo_regressions::provider().await;
    let reservation = ChildListener::reserve(std::net::Ipv4Addr::LOCALHOST.into());
    let bind = reservation.address.to_string();
    let origin = format!("http://{bind}");
    let started = Instant::now();
    let mut child = fixture.launch_readiness_sample(&bind, &address.to_string(), "isolated");
    until_ready_with_budget(
        &http(),
        &origin,
        "/readyz",
        &mut child,
        started,
        Duration::from_secs(10),
    )
    .await;
    child.kill().await.unwrap();
    provider.abort();
    assert!(provider.await.unwrap_err().is_cancelled());
    fixture.cleanup().await;
}

async fn member_claim_indexes(db: &Database) -> Vec<IndexModel> {
    let indexes: Vec<IndexModel> = db
        .collection::<Document>("agent_lifecycle_operations")
        .list_indexes()
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    indexes
        .into_iter()
        .filter(|index| {
            index
                .options
                .as_ref()
                .and_then(|options| options.name.as_deref())
                == Some("agent_lifecycle_member_claim")
        })
        .collect()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn pickup_index_prepares_on_existing_startup_receipt() {
    let fixture = Box::pin(Fixture::start_with_schema(0, false, false)).await;
    let commands = fixture.db.collection::<Document>("agent_commands");
    commands
        .drop_index("agent_command_pending_interrupt")
        .await
        .unwrap();
    let ledger = fixture.db.collection::<Document>(atomic_lifecycle::LEDGER);
    let id = doc! {"_id":format!("completed:{}", startup_schema::ID)};
    let receipt = ledger.find_one(id.clone()).await.unwrap().unwrap();
    assert_eq!(receipt.get_str("checksum").unwrap(), PRE_CAND13_CHECKSUM);
    let attempt_id = doc! {"_id": receipt.get_str("attempt").unwrap()};
    let attempt = ledger.find_one(attempt_id.clone()).await.unwrap().unwrap();

    for expected in ["prepared", "already_completed"] {
        let outcome = Box::pin(startup_schema::apply_fixture(
            &fixture.migration_db,
            true,
            false,
        ))
        .await
        .unwrap();
        assert_eq!(outcome["outcome"], expected);
        assert_eq!(
            ledger.find_one(id.clone()).await.unwrap(),
            Some(receipt.clone())
        );
        assert_eq!(
            ledger.find_one(attempt_id.clone()).await.unwrap(),
            Some(attempt.clone())
        );
        let indexes: Vec<_> = commands
            .list_indexes()
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap();
        let index = indexes
            .iter()
            .find(|index| {
                index
                    .options
                    .as_ref()
                    .and_then(|options| options.name.as_deref())
                    == Some("agent_command_pending_interrupt")
            })
            .unwrap();
        assert!(index
            .keys
            .iter()
            .eq(doc! {"queue_deadline":1,"_id":1,"agent_id":1}.iter()));
        assert_eq!(
            index.options.as_ref().unwrap().partial_filter_expression,
            Some(doc! {"status":"queued","record.receipt.envelope.command.type":"interrupt"})
        );
    }
    fixture.cleanup().await;
}
