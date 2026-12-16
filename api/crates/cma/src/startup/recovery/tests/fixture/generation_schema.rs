use super::*;
use cma_service_migrations::Runner;

pub(crate) async fn prepare_generation_schema(
    db: &Database,
    uri: &str,
    native: bool,
    predecessor: bool,
) -> (Database, url::Url, url::Url) {
    let operator_uri = fixture_user(
        db,
        uri,
        "fixture_operator",
        cma_service_migrations::operator_role(db.name(), atomic_lifecycle::LEDGER),
    )
    .await;
    let operator = Client::with_uri_str(operator_uri.as_str()).await.unwrap();
    atomic_lifecycle::runner(&operator.database(db.name()))
        .await
        .unwrap()
        .activate("Disposable fixture with drained legacy writers")
        .await
        .unwrap();

    let writer_uri = fixture_user(
        db,
        uri,
        "fixture_migrator",
        atomic_lifecycle::role(db.name(), true),
    )
    .await;
    let writer = Client::with_uri_str(writer_uri.as_str()).await.unwrap();
    let runner = atomic_lifecycle::runner(&writer.database(db.name()))
        .await
        .unwrap();
    let checksum = |id| runner.manifest(id).unwrap().checksum();
    let image = format!(
        "ghcr.io/fixture/cma-agent-manager@sha256:{}",
        "b".repeat(64)
    );
    let source = "a".repeat(40);
    let release = || Release {
        source: &source,
        image: &image,
    };
    atomic_lifecycle::apply(
        &runner,
        &checksum(atomic_lifecycle::MIGRATION_ID),
        release(),
    )
    .await
    .unwrap();
    runner
        .apply_outbox_owner_index(
            &checksum(Runner::OUTBOX_OWNER_INDEX_MIGRATION_ID),
            release(),
        )
        .await
        .unwrap();
    runner
        .apply_warm_pool_v2(&checksum(Runner::WARM_POOL_V2_MIGRATION_ID), release())
        .await
        .unwrap();
    let (migration_db, migration_uri) =
        startup_schema::provision(db, uri, operator_uri.as_str(), native, predecessor).await;
    (migration_db, migration_uri, operator_uri)
}
