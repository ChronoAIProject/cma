use cma_kit_mongo::client_options::{application, readiness};
use mongodb::options::ClientOptions;

#[tokio::test]
async fn application_defaults_preserve_explicit_limits_and_cap_the_default_minimum() {
    for (uri, expected) in [
        ("mongodb://localhost", (Some(64), Some(24))),
        ("mongodb://localhost/?maxPoolSize=8", (Some(8), Some(8))),
        ("mongodb://localhost/?minPoolSize=3", (Some(64), Some(3))),
        (
            "mongodb://localhost/?maxPoolSize=55&minPoolSize=7",
            (Some(55), Some(7)),
        ),
    ] {
        let options = application(uri, 64, 24).await.unwrap();
        assert_eq!((options.max_pool_size, options.min_pool_size), expected);
    }
}

#[tokio::test]
async fn dedicated_readiness_pool_preserves_uri_transport() {
    let uri = "mongodb://fixture@localhost/auth_db?replicaSet=fixture&tls=true&readPreference=secondaryPreferred&maxPoolSize=30&minPoolSize=5";
    let original = ClientOptions::parse(uri).await.unwrap();
    let app = application(uri, 64, 24).await.unwrap();
    let probe = readiness(uri, "app_db").await.unwrap();
    assert_eq!((app.max_pool_size, app.min_pool_size), (Some(30), Some(5)));
    assert_eq!(
        (probe.max_pool_size, probe.min_pool_size),
        (Some(1), Some(0))
    );
    assert_eq!(probe.default_database.as_deref(), Some("app_db"));
    assert_eq!(probe.hosts, original.hosts);
    assert_eq!(probe.repl_set_name, original.repl_set_name);
    assert_eq!(probe.tls, original.tls);
    assert_eq!(probe.selection_criteria, original.selection_criteria);
    assert!(probe.credential == original.credential);
}
