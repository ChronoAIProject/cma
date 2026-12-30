//! Encrypted, immutable Father activities retained independently of model commands.
use super::ContextStore;
use crate::rules::bot_context::{
    context_duplicate_readback, context_header_matches, context_insert_action, context_is_future,
    context_key_input, context_lookup, context_payload_matches, expiration_milliseconds,
    retained_fields_match, ContextInsertAction,
};
use cma_kit_mongo::{majority_collection, transactions::is_duplicate_key};
use layer2_core::{bots::BotError, StoreError};
use mongodb::{
    bson::{doc, DateTime, Document as BsonDocument},
    options::IndexOptions,
    Collection, Database, IndexModel,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;

pub const CONTEXT_COLLECTION: &str = "bot_setup_contexts";

// formal: no decision — Construct the retained context cleanup index.
pub fn context_index() -> IndexModel {
    IndexModel::builder()
        .keys(doc! {"expires_at": 1})
        .options(
            IndexOptions::builder()
                .expire_after(std::time::Duration::ZERO)
                .build(),
        )
        .build()
}

#[derive(Serialize, Deserialize)]
struct Document<Payload> {
    #[serde(rename = "_id")]
    id: String,
    document_schema_version: i64,
    expires_at: DateTime,
    payload: Payload,
}
/// The application supplies the existing deployment cipher and BSON envelope.
pub trait ContextCipher: Send + Sync {
    type Payload: Serialize + DeserializeOwned + Send + Sync;

    fn seal(&self, id: &str, plaintext: &str) -> Result<Self::Payload, StoreError>;

    fn open(&self, id: &str, payload: Self::Payload) -> Result<String, StoreError>;
}

/// Storage for verified Bot setup events.
pub struct MongoBotSetupContextStore<C: ContextCipher> {
    records: Collection<Document<C::Payload>>,
    cipher: C,
    schema_version: i64,
}

impl<C: ContextCipher> MongoBotSetupContextStore<C> {
    // formal: no decision — Open the same majority collection with the caller's cipher and schema version.
    pub fn new(database: &Database, cipher: C, schema_version: i64) -> Self {
        Self {
            records: majority_collection(database, CONTEXT_COLLECTION),
            cipher,
            schema_version,
        }
    }

    // formal: blocked — Insert the sealed context or check the retained copy. | MongoDB insert and duplicate classification, BSON clock, ContextCipher and serde_json | rules::bot_context::{context_insert_action, context_duplicate_readback, expiration_milliseconds, context_is_future, retained_fields_match} prove the write disposition, duplicate readback and expiry. | bot_setup::bot_context_redelivery_preserves_immutable_fields
    pub async fn retain(
        &self,
        binding: &str,
        conversation: &str,
        event: &str,
        expires_at: i64,
        context: &Value,
    ) -> Result<(), BotError> {
        let id = context_id(binding, conversation, event)?;
        let expires_at = context_expiry(expires_at, DateTime::now().timestamp_millis())?;
        let payload =
            serde_json::to_string(&serde_json::json!({"expires_at":expires_at,"context":context}))
                .map_err(|_| BotError::Unavailable)?;
        let row = Document {
            payload: self
                .cipher
                .seal(&id, &payload)
                .map_err(|_| BotError::Unavailable)?,
            id,
            expires_at: DateTime::from_millis(expires_at),
            document_schema_version: self.schema_version,
        };
        let inserted = self.records.insert_one(&row).await;
        match context_insert_action(
            inserted
                .map(|_| ())
                .map_err(|error| is_duplicate_key(&error)),
        ) {
            ContextInsertAction::Retained => Ok(()),
            ContextInsertAction::ReadExisting => {
                let retained = self.get(binding, conversation, event).await?;
                // Redelivery can carry a newly sealed reply reference, but the
                // authenticated event identity and full original activity cannot change.
                if !context_duplicate_readback(
                    retained.as_ref().map(|row| same_redelivery(row, context)),
                ) {
                    return Err(BotError::Conflict);
                }
                Ok(())
            }
            ContextInsertAction::Unavailable => Err(BotError::Unavailable),
        }
    }

    // formal: blocked — Read and authenticate the live row. | MongoDB find_one, BSON clock, ContextCipher and serde_json | rules::bot_context::{context_lookup, context_header_matches, context_payload_matches} prove the key, exclusive expiry selector and exact retained identity. | bot_setup::bot_context_store_pins_ttl_schema_and_identity
    pub async fn get(
        &self,
        binding: &str,
        conversation: &str,
        event: &str,
    ) -> Result<Option<Value>, BotError> {
        let id = context_id(binding, conversation, event)?;
        let lookup = context_lookup(&id, DateTime::now().timestamp_millis());
        let mut expiry = BsonDocument::new();
        expiry.insert(
            lookup.expiry_operator,
            DateTime::from_millis(lookup.observed_millis),
        );
        let mut filter = BsonDocument::new();
        filter.insert(lookup.identity_field, lookup.id);
        filter.insert(lookup.expiry_field, expiry);
        let Some(row) = self
            .records
            .find_one(filter)
            .await
            .map_err(|_| BotError::Unavailable)?
        else {
            return Ok(None);
        };
        context_row_matches(
            row.document_schema_version,
            self.schema_version,
            &row.id,
            &id,
        )?;
        let plaintext = self
            .cipher
            .open(&id, row.payload)
            .map_err(|_| BotError::Unavailable)?;
        let retained: Value =
            serde_json::from_str(&plaintext).map_err(|_| BotError::Unavailable)?;
        Ok(Some(read_context_payload(
            &retained,
            row.expires_at.timestamp_millis(),
            conversation,
            event,
        )?))
    }
}

// formal: blocked — Derive the store key from the existing canonical encoding. | serde_json canonical serialization and the existing digest call | rules::bot_context::context_key_input proves the exact ordered binding, conversation and event tuple. | bot_setup::bot_context_store_pins_ttl_schema_and_identity
fn context_id(binding: &str, conversation: &str, event: &str) -> Result<String, BotError> {
    layer2_core::profiles::content_digest(&context_key_input(binding, conversation, event))
        .map_err(|_| BotError::Unavailable)
}

#[async_trait::async_trait]
impl<C: ContextCipher> ContextStore for MongoBotSetupContextStore<C> {
    // formal: no decision — Forward the context retention to this store.
    async fn retain(
        &self,
        binding: &str,
        conversation: &str,
        event: &str,
        expires_at: i64,
        context: &Value,
    ) -> Result<(), BotError> {
        self.retain(binding, conversation, event, expires_at, context)
            .await
    }

    // formal: no decision — Forward the retained context read to this store.
    async fn get(
        &self,
        binding: &str,
        conversation: &str,
        event: &str,
    ) -> Result<Option<Value>, BotError> {
        self.get(binding, conversation, event).await
    }
}

/// Compare only the retained immutable fields of the redelivery.
// formal: blocked — Compare the immutable fields with JSON equality. | serde_json::Value structural equality | rules::bot_context::retained_fields_match checks every field of both ordered projections. | bot_setup::bot_context_redelivery_preserves_immutable_fields
pub fn same_redelivery(retained: &Value, offered: &Value) -> bool {
    retained_fields_match(
        retained["channel_id"] == offered["channel_id"],
        retained["conversation_id"] == offered["conversation_id"],
        retained["activity"] == offered["activity"],
    )
}

/// The stored payload must name the exact row expiry, conversation and event.
// formal: blocked — Validate the decrypted JSON event and return its context. | serde_json::Value field projection | rules::bot_context::context_payload_matches proves the expiry and both exact identities from plain data. | bot_setup::bot_context_payload_requires_exact_retained_evidence
pub fn read_context_payload(
    retained: &Value,
    expiry: i64,
    conversation: &str,
    event: &str,
) -> Result<Value, BotError> {
    let context = &retained["context"];
    if !context_payload_matches(
        retained["expires_at"].as_i64(),
        expiry,
        context["conversation_id"].as_str(),
        conversation,
        context["activity"]["event_id"].as_str(),
        event,
    ) {
        return Err(BotError::Unavailable);
    }
    Ok(context.clone())
}

/// Return the exact future expiry for an event, using the supplied clock observation.
// formal: core — Carry forward the checked millisecond expiry and strict future decision. | rules::bot_context::expiration_milliseconds, context_is_future
pub fn context_expiry(expires_at: i64, now: i64) -> Result<i64, BotError> {
    let expires_at = expiration_milliseconds(expires_at).ok_or(BotError::Forbidden)?;
    if !context_is_future(expires_at, now) {
        return Err(BotError::Forbidden);
    }
    Ok(expires_at)
}

/// Refuse a stored row whose identity or schema differs from the requested record.
// formal: core — Map either failed retained row check to the wire refusal. | rules::bot_context::context_header_matches
pub fn context_row_matches(
    schema: i64,
    expected_schema: i64,
    id: &str,
    expected_id: &str,
) -> Result<(), BotError> {
    if context_header_matches(schema, expected_schema, id, expected_id) {
        Ok(())
    } else {
        Err(BotError::Unavailable)
    }
}
