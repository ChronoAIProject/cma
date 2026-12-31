//! Ownership collection startup and qualification client construction.

use super::*;
use cma_sandbox_domain::placement::WorkScope;
use mongodb::{
    options::{ClientOptions, IndexOptions},
    IndexModel,
};

pub fn active_member(scope: &WorkScope<'_>) -> Document {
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

impl<S: OwnershipSession> MongoAgentOwnership<S> {
    pub async fn open(client: &Client, name: &str) -> Result<Self, OwnershipError> {
        Self::prepare_schema(&client.database(name)).await?;
        Self::open_existing(client, name)
    }

    pub fn open_existing(client: &Client, name: &str) -> Result<Self, OwnershipError> {
        let receiver_diagnostics_enabled = S::receiver_diagnostics_enabled()?;
        Ok(Self::from_database(
            client,
            client.database(name),
            receiver_diagnostics_enabled,
        ))
    }

    pub async fn prepare_schema(database: &Database) -> Result<(), OwnershipError> {
        S::ensure_collections(database, &[MEMBERS, OWNERS])
            .await
            .map_err(unavailable)?;
        let store = Self::from_database(database.client(), database.clone(), false);
        S::ensure_index(
            &store.members,
            IndexModel::builder()
                .keys(doc! {"expires_at": 1})
                .options(
                    IndexOptions::builder()
                        .name("agent_manager_members_expiry".to_owned())
                        .expire_after(Duration::ZERO)
                        .build(),
                )
                .build(),
        )
        .await
        .map_err(unavailable)?;
        // Never expire owner rows: their epoch is the permanent high watermark.
        S::ensure_index(
            &store.owners,
            IndexModel::builder()
                .keys(doc! {"instance_id": 1, "expires_at": 1})
                .build(),
        )
        .await
        .map_err(unavailable)?;
        Ok(())
    }

    pub fn from_database(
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
            members: majority_collection(&database, MEMBERS),
            owners: majority_collection(&database, OWNERS),
            database,
            session: PhantomData,
        }
    }

    pub fn with_client(&self, client: &Client) -> Self {
        let database = client.database(self.database.name());
        Self {
            client: client.clone(),
            heartbeat_client: self.heartbeat_client.clone(),
            receiver_diagnostics_enabled: self.receiver_diagnostics_enabled,
            startup_document_containment: self.startup_document_containment,
            admission: self.admission.clone(),
            members: majority_collection(&database, MEMBERS),
            owners: majority_collection(&database, OWNERS),
            database,
            session: PhantomData,
        }
    }

    // A separate admission queue cannot protect a heartbeat waiting on
    // the business connection pool. The renewal and majority read are serial.
    pub fn heartbeat_client(mut options: ClientOptions) -> mongodb::error::Result<Client> {
        options.min_pool_size = Some(1);
        options.max_pool_size = Some(1);
        // The application pool's connection ids can overlap with this client's.
        // Reusing its observer corrupts checkout pairing and occupancy counts.
        let commands = options.command_event_handler.take();
        S::observe_heartbeat_pool(&mut options);
        options.command_event_handler = commands;
        Client::with_options(options)
    }
}
