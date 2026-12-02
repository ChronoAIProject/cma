use super::*;
use crate::startup::recovery::tests::mongo::{bind_test_address, http, until_ready};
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
        "native_cold_pool_retirements",
    ] {
        fixture
            .db
            .collection::<Document>(collection)
            .drop()
            .await
            .unwrap();
    }

    let (provider, surface) = mongo_regressions::provider().await;
    let bind = bind_test_address();
    let origin = format!("http://{bind}");
    fixture.db.run_command(doc! {"profile":2}).await.unwrap();
    let launched = profile::clock(&fixture.db).await;
    let started = Instant::now();
    let mut process = fixture.launch_readiness_sample(&bind, &provider.to_string(), "isolated");
    let http = http();
    until_ready(&http, &origin, "/readyz", &mut process, started).await;
    let first_response = profile::clock(&fixture.db).await;
    until_ready(&http, &origin, "/ready", &mut process, started).await;
    profile::assert_no_startup_ddl(&fixture.db, launched, first_response).await;

    process.kill().await.unwrap();
    surface.abort();
    fixture.cleanup().await;
}
