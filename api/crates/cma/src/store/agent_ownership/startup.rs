//! Ownership collection startup and qualification client construction.

#[cfg(feature = "qualification-hooks")]
use layer2_core::agent_ownership::OwnershipStore;
use layer2_core::agent_ownership::{OwnershipError, WorkScope};
use mongodb::{
    bson::{doc, Document},
    Client, Database,
};

use super::{failure, unavailable, MongoAgentOwnership, MEMBERS, OWNERS};
use crate::store::durability::majority_collection;

pub(crate) fn active_member(scope: &WorkScope<'_>) -> Document {
    doc! {
        "_id": scope.member_instance_id,
        "protocol": i64::from(scope.protocol),
        "draining": false,
        "$expr": { "$and": [
            { "$eq": [{ "$type": "$expires_at" }, "date"] },
            { "$gt": ["$expires_at", "$$NOW"] },
        ] },
    }
}

impl MongoAgentOwnership {
    #[cfg(test)]
    pub(crate) async fn open(client: &Client, name: &str) -> Result<Self, OwnershipError> {
        Self::prepare_schema(&client.database(name)).await?;
        Self::open_existing(client, name)
    }

    pub(in crate::store) fn open_existing(
        client: &Client,
        name: &str,
    ) -> Result<Self, OwnershipError> {
        let receiver_diagnostics_enabled = failure::diagnostics_enabled(std::env::var(
            "CHRONO_AGENT_MANAGER_OWNERSHIP_DIAGNOSTICS_ENABLED",
        ))?;
        Ok(Self::from_database(
            client,
            client.database(name),
            receiver_diagnostics_enabled,
        ))
    }

    pub(in crate::store) async fn prepare_schema(
        database: &Database,
    ) -> Result<(), OwnershipError> {
        crate::store::schema::ensure_collections(database, &[MEMBERS, OWNERS])
            .await
            .map_err(unavailable)?;
        let store = Self::from_database(database.client(), database.clone(), false);
        crate::store::schema::startup_indexes(
            &store.members,
            [mongodb::IndexModel::builder()
                .keys(doc! {"expires_at": 1})
                .options(
                    mongodb::options::IndexOptions::builder()
                        .name("agent_manager_members_expiry".to_owned())
                        .expire_after(std::time::Duration::ZERO)
                        .build(),
                )
                .build()],
        )
        .await
        .map_err(unavailable)?;
        // Never expire owner rows: their epoch is the permanent high watermark.
        crate::store::schema::startup_indexes(
            &store.owners,
            [mongodb::IndexModel::builder()
                .keys(doc! {"instance_id": 1, "expires_at": 1})
                .build()],
        )
        .await
        .map_err(unavailable)?;
        Ok(())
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
            heartbeat_client: None,
            receiver_diagnostics_enabled,
            startup_document_containment: false,
            admission: None,
            challenges: Default::default(),
            members: majority_collection(&database, MEMBERS),
            owners: majority_collection(&database, OWNERS),
            database,
        }
    }

    pub(in crate::store) fn with_client(&self, client: &Client) -> Self {
        let database = client.database(self.database.name());
        Self {
            client: client.clone(),
            heartbeat_client: self.heartbeat_client.clone(),
            receiver_diagnostics_enabled: self.receiver_diagnostics_enabled,
            startup_document_containment: self.startup_document_containment,
            admission: self.admission.clone(),
            challenges: self.challenges.clone(),
            members: majority_collection(&database, MEMBERS),
            owners: majority_collection(&database, OWNERS),
            database,
        }
    }

    // A separate admission queue cannot protect a heartbeat waiting on
    // the business connection pool. The renewal and majority read are serial.
    pub(in crate::store) fn heartbeat_client(
        mut options: mongodb::options::ClientOptions,
    ) -> mongodb::error::Result<Client> {
        options.min_pool_size = Some(1);
        options.max_pool_size = Some(1);
        // The application pool's connection ids can overlap with this client's.
        // Reusing its observer corrupts checkout pairing and occupancy counts.
        let commands = options.command_event_handler.take();
        crate::store::mongo_latency::observe_pool(&mut options, "heartbeat", "heartbeat");
        options.command_event_handler = commands;
        Client::with_options(options)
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
