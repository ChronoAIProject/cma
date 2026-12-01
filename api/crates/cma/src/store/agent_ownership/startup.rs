//! Ownership collection startup and qualification client construction.

use layer2_core::agent_ownership::OwnershipError;
#[cfg(feature = "qualification-hooks")]
use layer2_core::agent_ownership::OwnershipStore;
use mongodb::{bson::doc, Client, Database};

use super::{failure, unavailable, MongoAgentOwnership, MEMBERS, OWNERS};
use crate::store::durability::majority_collection;

impl MongoAgentOwnership {
    pub(crate) async fn open(client: &Client, name: &str) -> Result<Self, OwnershipError> {
        use crate::config::effective::late;
        let receiver_diagnostics_enabled = late::flag(
            &late::OWNERSHIP_DIAGNOSTICS,
            failure::diagnostics_enabled,
            |parsed| parsed.as_ref().ok().copied(),
        )?;
        let database = client.database(name);
        crate::store::schema::initialize_collections(&database, &[MEMBERS, OWNERS])
            .await
            .map_err(unavailable)?;
        let store = Self::from_database(client, database, receiver_diagnostics_enabled);
        store
            .members
            .create_index(
                mongodb::IndexModel::builder()
                    .keys(doc! {"expires_at": 1})
                    .options(
                        mongodb::options::IndexOptions::builder()
                            .name("agent_manager_members_expiry".to_owned())
                            .expire_after(std::time::Duration::ZERO)
                            .build(),
                    )
                    .build(),
            )
            .await
            .map_err(unavailable)?;
        // Never expire owner rows: their epoch is the permanent high watermark.
        store
            .owners
            .create_index(
                mongodb::IndexModel::builder()
                    .keys(doc! {"instance_id": 1, "expires_at": 1})
                    .build(),
            )
            .await
            .map_err(unavailable)?;
        Ok(store)
    }

    #[cfg(test)]
    pub(in crate::store) fn handles(client: &Client, name: &str) -> Self {
        Self::from_database(client, client.database(name), false)
    }

    fn from_database(
        client: &Client,
        database: Database,
        receiver_diagnostics_enabled: bool,
    ) -> Self {
        Self {
            client: client.clone(),
            receiver_diagnostics_enabled,
            startup_document_containment: false,
            admission: None,
            members: majority_collection(&database, MEMBERS),
            owners: majority_collection(&database, OWNERS),
            database,
        }
    }

    #[cfg(feature = "qualification-hooks")]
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
        Ok(std::sync::Arc::new(Self::from_database(
            &client, database, false,
        )))
    }
}
