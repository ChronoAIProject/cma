//! Ownership collection startup and qualification client construction.

use super::*;
use cma_sandbox_domain::placement::WorkScope;
use futures_util::TryFutureExt;
use mongodb::{
    options::{ClientOptions, IndexOptions},
    IndexModel,
};

// formal: no decision — Build the filter of a live member for one work scope.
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
    // formal: no decision — Prepare the collections, then open them.
    pub async fn open(client: &Client, name: &str) -> Result<Self, OwnershipError> {
        Self::prepare_schema(&client.database(name))
            .await
            .and_then(|()| Self::open_existing(client, name))
    }

    // formal: no decision — Open the collections with the program's diagnostics setting.
    pub fn open_existing(client: &Client, name: &str) -> Result<Self, OwnershipError> {
        S::receiver_diagnostics_enabled()
            .map(|enabled| Self::from_database(client, client.database(name), enabled))
    }

    // formal: no decision — Create the two collections and their indexes.
    pub async fn prepare_schema(database: &Database) -> Result<(), OwnershipError> {
        let store = Self::from_database(database.client(), database.clone(), false);
        let expiry = IndexModel::builder()
            .keys(doc! {"expires_at": 1})
            .options(
                IndexOptions::builder()
                    .name("agent_manager_members_expiry".to_owned())
                    .expire_after(Duration::ZERO)
                    .build(),
            )
            .build();
        // Never expire owner rows: their epoch is the permanent high watermark.
        let owner = IndexModel::builder()
            .keys(doc! {"instance_id": 1, "expires_at": 1})
            .build();
        S::ensure_collections(database, &[MEMBERS, OWNERS])
            .map_err(unavailable)
            .and_then(|()| S::ensure_index(&store.members, expiry).map_err(unavailable))
            .and_then(|()| S::ensure_index(&store.owners, owner).map_err(unavailable))
            .await
    }

    // formal: no decision — Bind the store to one database.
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

    // formal: no decision — Bind the same store to another client.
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
    // formal: no decision — Build a client with one connection of its own for heartbeats.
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
