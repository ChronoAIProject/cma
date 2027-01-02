//! Construct the isolated MongoDB client for bounded reporting reads.
use crate::{
    report_store_startup_rules::{reporting_pool_settings, REPORT_POOL_DEADLINE_SECONDS},
    sandbox_metrics::Result,
    transaction_scope::Policy,
    unavailable, ReportingStore,
};
use mongodb::{options::ClientOptions, Client, Database};
use std::time::Duration;

pub mod pressure;

pub const DB_DEADLINE: Duration = Duration::from_secs(REPORT_POOL_DEADLINE_SECONDS);

// formal: core — Apply the proved reporting pool settings between MongoDB URI parsing and client creation. | report_store_startup_rules::reporting_pool_settings
pub async fn connect(
    uri: &str,
    database: &str,
    pool_size: u32,
    configure_observation: impl FnOnce(&mut ClientOptions),
) -> Result<(Client, Database)> {
    let mut options = ClientOptions::parse(uri).await.map_err(unavailable)?;
    configure_pool(&mut options, pool_size);
    configure_observation(&mut options);
    let client = Client::with_options(options).map_err(unavailable)?;
    let database = client.database(database);
    Ok((client, database))
}

// formal: core — Apply the proved settings after MongoDB parses the original application URI. | report_store_startup_rules::reporting_pool_settings
pub fn configure_pool(options: &mut ClientOptions, pool_size: u32) {
    let settings = reporting_pool_settings(pool_size);
    options.max_pool_size = Some(settings.max_pool_size);
    options.min_pool_size = Some(settings.min_pool_size);
    options.max_connecting = Some(settings.max_connecting);
    options.connect_timeout = Some(Duration::from_secs(settings.connect_timeout_seconds));
    options.server_selection_timeout =
        Some(Duration::from_secs(settings.server_selection_timeout_seconds));
}

// formal: core — Connect the MongoDB store with its proved reporting pool settings before publishing the successful-open diagnostic. | report_store_startup_rules::reporting_pool_settings
pub async fn open_reporting_store(
    uri: &str,
    database: &str,
    key: &[u8],
    pool_size: u32,
    transaction_policy: Policy,
    configure_observation: impl FnOnce(&mut ClientOptions),
    ready: impl FnOnce(),
) -> Result<ReportingStore> {
    let (client, db) = connect(uri, database, pool_size, configure_observation).await?;
    ready();
    Ok(ReportingStore::new(client, db, key, transaction_policy))
}
