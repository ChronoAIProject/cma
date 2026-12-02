use super::*;

pub(super) async fn provision(db: &Database, uri: &str, empty: bool) -> Database {
    use crate::store::migrations::startup_schema;
    let mut schema_uri = fixture_user(
        db,
        uri,
        "fixture_schema_migrator",
        startup_schema::fixture_role(db).await.unwrap(),
    )
    .await;
    schema_uri
        .query_pairs_mut()
        .append_pair("appName", "fixture-routing-migrator");
    let schema_writer = Client::with_uri_str(schema_uri.as_str()).await.unwrap();
    let schema_db = schema_writer.database(db.name());
    Box::pin(startup_schema::provision_fixture(&schema_db))
        .await
        .unwrap();
    if empty {
        crate::store::runtime_routing::MongoRuntimeRouting::prepare_native_cutover(
            &schema_db, "fixture",
        )
        .await
        .unwrap();
    }
    schema_db
}
