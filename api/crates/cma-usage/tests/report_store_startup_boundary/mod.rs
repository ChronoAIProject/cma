use cma_usage::pool::{configure_pool, DB_DEADLINE};
use cma_usage::report_store_startup_rules::{report_bulk_update_allowed, report_bulk_update_applied};
use mongodb::options::ClientOptions;

#[tokio::test]
async fn pool_configuration_overrides_the_parsed_driver_settings() {
    let mut options = ClientOptions::parse(
        "mongodb://localhost:27017/?maxPoolSize=30&minPoolSize=20&maxConnecting=2&connectTimeoutMS=9000&serverSelectionTimeoutMS=9000",
    )
    .await
    .unwrap();
    configure_pool(&mut options, 16);
    assert_eq!(options.max_pool_size, Some(16));
    assert_eq!(options.min_pool_size, Some(0));
    assert_eq!(options.max_connecting, Some(1));
    assert_eq!(options.connect_timeout, Some(DB_DEADLINE));
    assert_eq!(options.server_selection_timeout, Some(DB_DEADLINE));
    assert_eq!(DB_DEADLINE.as_secs(), 2);
}

#[test]
fn bulk_update_bound_and_reply_failures_use_the_original_edges() {
    assert!(report_bulk_update_allowed(0));
    assert!(report_bulk_update_allowed(200));
    assert!(!report_bulk_update_allowed(201));
    assert!(report_bulk_update_applied(None, false));
    assert!(report_bulk_update_applied(Some(0), false));
    assert!(!report_bulk_update_applied(Some(1), false));
    assert!(!report_bulk_update_applied(None, true));
    assert!(!report_bulk_update_applied(Some(0), true));
}
