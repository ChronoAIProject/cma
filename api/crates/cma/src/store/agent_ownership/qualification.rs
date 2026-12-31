//! An isolated client for the qualification renewal.

use super::MongoAgentOwnership;
use layer2_core::agent_ownership::OwnershipStore;
use mongodb::{bson::doc, Client};

pub(crate) async fn prepare_qualification_renewal(
    uri: &str,
    name: &str,
) -> Result<std::sync::Arc<dyn OwnershipStore>, &'static str> {
    let mut options = mongodb::options::ClientOptions::parse(uri)
        .await
        .map_err(|_| "qualification MongoDB configuration refused")?;
    options.app_name = Some("cma-qualification-renewal".into());
    options.min_pool_size = Some(0);
    options.max_pool_size = Some(1);
    crate::store::transaction_barrier::bind(&mut options, name);
    let client =
        Client::with_options(options).map_err(|_| "qualification MongoDB client refused")?;
    let database = client.database(name);
    // Open and verify this separate pool before the local plan can arm.
    // The ordinary composition owns collections, indexes and all other calls.
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        database.run_command(doc! {"ping": 1}),
    )
    .await
    .map_err(|_| "qualification MongoDB startup timed out")?
    .map_err(|_| "qualification MongoDB startup failed")?;
    Ok(std::sync::Arc::new(MongoAgentOwnership::from_database(
        &client, database, false,
    )))
}
