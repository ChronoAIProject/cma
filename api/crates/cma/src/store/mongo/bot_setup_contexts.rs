//! Compose the retained Bot setup context store with the application cipher.
use crate::store::{
    durability::majority_collection,
    encryption::{AuthCipher, AuthEncryptionKey, CipherEnvelope},
    schema::{self, DOCUMENT_SCHEMA_VERSION},
};
use cma_gateway::bot_setup::context_store::{
    context_index, ContextCipher, MongoBotSetupContextStore as GatewayContextStore,
    CONTEXT_COLLECTION,
};
use layer2_core::StoreError;
use mongodb::{bson::Document, Database};

impl ContextCipher for AuthCipher {
    // formal: no decision — Retain the established ciphertext representation and its associated data.
    fn seal(&self, id: &str, plaintext: &str) -> Result<Self::Payload, StoreError> {
        AuthCipher::seal(
            self,
            "bot-setup-context",
            id.as_bytes(),
            "activity",
            plaintext,
        )
    }

    // formal: no decision — Open the ciphertext using the same context and associated data.
    fn open(&self, id: &str, payload: Self::Payload) -> Result<String, StoreError> {
        AuthCipher::open(
            self,
            "bot-setup-context",
            id.as_bytes(),
            "activity",
            payload,
        )
    }

    type Payload = CipherEnvelope;
}

pub(crate) type MongoBotSetupContextStore = GatewayContextStore<AuthCipher>;

pub(in crate::store) async fn prepare_schema(database: &Database) -> Result<(), StoreError> {
    schema::ensure_collections(database, &[CONTEXT_COLLECTION]).await?;
    let records = majority_collection::<Document>(database, CONTEXT_COLLECTION);
    schema::startup_indexes(&records, [context_index()])
        .await
        .map_err(|_| StoreError::Unavailable("setup context index unavailable".into()))
}

pub(in crate::store) fn handles(
    database: &Database,
    deployment: &str,
    key: &AuthEncryptionKey,
) -> Result<MongoBotSetupContextStore, StoreError> {
    let cipher = AuthCipher::new(deployment, key)?;
    Ok(MongoBotSetupContextStore::new(
        database,
        cipher,
        DOCUMENT_SCHEMA_VERSION,
    ))
}

#[cfg(test)]
pub(crate) async fn open(
    client: &mongodb::Client,
    database: &str,
    deployment: &str,
    key: &AuthEncryptionKey,
) -> Result<MongoBotSetupContextStore, StoreError> {
    let database = client.database(database);
    prepare_schema(&database).await?;
    handles(&database, deployment, key)
}
