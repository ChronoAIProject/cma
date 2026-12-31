use super::*;
use crate::startup::recovery::tests::mongo::{ChildListener, http, until_ready};
use crate::store::usage_reports::JOBS;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_migration_provisions_reporting_before_serving() {
    let fixture = Fixture::start(0, false).await;
    let reports = fixture.db.collection::<Document>(JOBS);
    let indexes = reports.list_index_names().await.unwrap();
    for index in [
        "query_hash_1",
        "expires_at_1",
        "reserved_1_cleanup_at_1__id_1",
    ] {
        assert!(
            indexes.iter().any(|actual| actual == index),
            "the startup migration must provision {JOBS}.{index}"
        );
    }

    for collection in [
        "agent_read_observers_v1",
        "released_runtimes",
        "released_runtime_transitions",
    ] {
        fixture
            .db
            .collection::<Document>(collection)
            .drop()
            .await
            .unwrap();
    }

    let (provider, surface) = mongo_regressions::provider().await;
    let reservation = ChildListener::reserve(std::net::Ipv4Addr::LOCALHOST.into());
    let bind = reservation.address.to_string();
    let origin = format!("http://{bind}");
    fixture.db.run_command(doc! {"profile":2}).await.unwrap();
    let mut before = fixture.db.list_collection_names().await.unwrap();
    assert!(
        before
            .iter()
            .any(|name| name == "native_cold_pool_retirements"),
        "the migration must provision the global reconciliation lease before serving"
    );
    before.sort_unstable();
    let launched = profile::clock(&fixture.db).await;
    let started = Instant::now();
    let mut process = fixture.launch_readiness_sample(&bind, &provider.to_string(), "isolated");
    let http = http();
    until_ready(&http, &origin, "/readyz", &mut process, started).await;
    let first_response = profile::clock(&fixture.db).await;
    until_ready(&http, &origin, "/ready", &mut process, started).await;
    profile::assert_no_startup_ddl(&fixture.db, launched, first_response).await;

    let profiler = fixture.db.collection::<Document>("system.profile");
    // On an empty queue the worker checks for an eligible job by ID and
    // returns before acquiring a lease or issuing findAndModify.
    timeout(Duration::from_secs(15), async {
        loop {
            if profiler
                .find_one(doc! {
                    "appName": profile::APP,
                    "ts": {"$gt":first_response},
                    "command.find": JOBS,
                    "command.filter.logical_expires_at": {"$exists":true},
                    "command.projection": {"_id":1},
                    "nreturned": 0,
                    "errCode": {"$exists":false},
                    "exception": {"$exists":false},
                    "ok": {"$ne":0},
                })
                .await
                .unwrap()
                .is_some()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("reporting worker must use the pre-provisioned collection after readiness");
    let after_worker = profile::clock(&fixture.db).await;
    assert!(
        profiler
            .find_one(doc! {
                "appName": profile::APP,
                "ts": {"$gte":launched, "$lte":after_worker},
                "command.findAndModify": JOBS,
            })
            .await
            .unwrap()
            .is_none(),
        "the worker must not claim work on an empty report queue"
    );
    profile::assert_no_startup_ddl(&fixture.db, first_response, after_worker).await;
    let mut after = fixture.db.list_collection_names().await.unwrap();
    after.sort_unstable();
    assert_eq!(
        after, before,
        "serving must not materialize new collections"
    );

    process.kill().await.unwrap();
    surface.abort();
    fixture.cleanup().await;
}
