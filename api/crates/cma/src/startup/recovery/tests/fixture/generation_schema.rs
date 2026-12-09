use super::*;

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
    let manifest = runner.manifest(atomic_lifecycle::MIGRATION_ID).unwrap();
    let image = format!(
        "ghcr.io/fixture/cma-agent-manager@sha256:{}",
        "b".repeat(64)
    );
    atomic_lifecycle::apply(
        &runner,
        &manifest.checksum(),
        Release {
            source: &"a".repeat(40),
            image: &image,
        },
    )
    .await
    .unwrap();
    let (migration_db, migration_uri) =
        startup_schema::provision(db, uri, operator_uri.as_str(), native, predecessor).await;
    (migration_db, migration_uri, operator_uri)
}
