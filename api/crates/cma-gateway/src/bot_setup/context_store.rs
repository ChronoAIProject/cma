//! Encrypted, immutable Father activities retained independently of model commands.
use super::ContextStore;
use crate::rules::bot_context::{
    context_header_matches, context_is_future, context_payload_matches, expiration_milliseconds,
    retained_fields_match,
};
use cma_kit_mongo::{majority_collection, transactions::is_duplicate_key};
use layer2_core::{bots::BotError, StoreError};
use mongodb::{
    bson::{doc, DateTime},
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

    // Proof open — Apply the immutable store effect, retaining the existing duplicate-key readback and driver refusals.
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
        match self.records.insert_one(&row).await {
            Ok(_) => Ok(()),
            Err(error) if is_duplicate_key(&error) => {
                let retained = self
                    .get(binding, conversation, event)
                    .await?
                    .ok_or(BotError::Conflict)?;
                // Redelivery can carry a newly sealed reply reference, but the
                // authenticated event identity and full original activity cannot change.
                if !same_redelivery(&retained, context) {
                    return Err(BotError::Conflict);
                }
                Ok(())
            }
            Err(_) => Err(BotError::Unavailable),
        }
    }

    // Proof open — Read only live rows, check the index evidence and open the supplied typed envelope before validating the retained fields.
    pub async fn get(
        &self,
        binding: &str,
        conversation: &str,
        event: &str,
    ) -> Result<Option<Value>, BotError> {
        let id = context_id(binding, conversation, event)?;
        let Some(row) = self
            .records
            .find_one(doc! {"_id": &id,"expires_at":{"$gt":DateTime::now()}})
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

// Proof open — Keep the exact domain serialization framing before invoking the existing digest.
fn context_id(binding: &str, conversation: &str, event: &str) -> Result<String, BotError> {
    layer2_core::profiles::content_digest(&(binding, conversation, event))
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
