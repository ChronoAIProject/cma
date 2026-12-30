//! Encode binding MongoDB records and check their indexed identity on readback.
use crate::rules::binding_index::{check_index, IndexCheck};
use cma_kit_mongo::{record_bson, signed};
use layer2_core::sandbox::{
    binding::{
        store::{binding_has_work, conversation_has_work, conversation_storage_key},
        BindingConversation, ConversationResetState, ProviderBinding,
    },
    store::SandboxStoreError,
};
use mongodb::bson::{doc, Document};

pub const RESET_STATE_FIELD: &str = "conversation_resets_v1";

// Proof open — Bind the BSON field, exact decoder refusal and aggregate format validation independently.
pub fn read_reset_state(
    binding: &ProviderBinding,
    row: &Document,
) -> Result<ConversationResetState, SandboxStoreError> {
    let state: Option<ConversationResetState> = row
        .get(RESET_STATE_FIELD)
        .map(|value| mongodb::bson::deserialize_from_bson(value.clone()))
        .transpose()
        .map_err(|_| SandboxStoreError::Corrupt("invalid conversation reset state".into()))?;
    ConversationResetState::validate_format(binding, state.as_ref())
        .map_err(SandboxStoreError::Corrupt)?;
    Ok(state.unwrap_or_default())
}

// Proof open — Prove the aggregate validity and ordered BSON envelope writes before Serde serializes the retained record.
pub fn binding_document(
    value: &ProviderBinding,
    document_schema_version: i64,
) -> Result<Document, SandboxStoreError> {
    value.validate().map_err(SandboxStoreError::Corrupt)?;
    Ok(
        doc! {"_id": &value.binding_id, "document_schema_version": document_schema_version,
        "revision": integer(value.revision)?, "generation": integer(value.generation)?,
        "pending": binding_has_work(value), "record": record_bson(value).map_err(SandboxStoreError::Corrupt)?},
    )
}

// Proof open — Prove the aggregate refusal precedence and the BSON identity and pending field observations passed to the verified index rule.
pub fn binding_record(
    doc: &Document,
    value: ProviderBinding,
) -> Result<ProviderBinding, SandboxStoreError> {
    value.validate().map_err(SandboxStoreError::Corrupt)?;
    check_document_index(
        doc,
        doc.get_str("_id").ok() == Some(value.binding_id.as_str()),
        value.revision,
        value.generation,
        binding_has_work(&value),
        "binding index disagrees with its record",
    )?;
    Ok(value)
}

// Proof open — Prove the conversation validity, retained partition and version ordering before the BSON writer runs.
pub fn conversation_document(
    value: &BindingConversation,
    document_schema_version: i64,
) -> Result<Document, SandboxStoreError> {
    value.validate().map_err(SandboxStoreError::Corrupt)?;
    Ok(
        doc! {"_id": conversation_storage_key(value), "document_schema_version": document_schema_version,
        "binding_id": &value.binding_id, "generation": integer(value.generation)?, "conversation_id": &value.conversation_id,
        "revision": integer(value.revision)?, "pending": conversation_has_work(value),
        "record": record_bson(value).map_err(SandboxStoreError::Corrupt)?},
    )
}

// Proof open — Prove the conversation validity and exact BSON identity and pending observations before the verified index rule.
pub fn conversation_record(
    doc: &Document,
    value: BindingConversation,
) -> Result<BindingConversation, SandboxStoreError> {
    value.validate().map_err(SandboxStoreError::Corrupt)?;
    check_document_index(
        doc,
        doc.get_str("_id").ok() == Some(conversation_storage_key(&value).as_str())
            && doc.get_str("binding_id").ok() == Some(value.binding_id.as_str())
            && doc.get_str("conversation_id").ok() == Some(value.conversation_id.as_str()),
        value.revision,
        value.generation,
        conversation_has_work(&value),
        "binding conversation index disagrees with its record",
    )?;
    Ok(value)
}

// formal: core — Read BSON longs and pending bit and preserve the exact index refusal selected by the pure check. | rules::binding_index::check_index
fn check_document_index(
    doc: &Document,
    identity: bool,
    revision: u64,
    generation: u64,
    pending: bool,
    index_error: &str,
) -> Result<(), SandboxStoreError> {
    match check_index(
        identity,
        revision,
        generation,
        doc.get_i64("revision").ok(),
        doc.get_i64("generation").ok(),
        pending,
        doc.get_bool("pending").ok(),
    ) {
        IndexCheck::Match => Ok(()),
        IndexCheck::Mismatch => Err(SandboxStoreError::Corrupt(index_error.into())),
        IndexCheck::VersionOutOfRange => Err(SandboxStoreError::Corrupt(
            "binding version exceeds the BSON integer range".into(),
        )),
    }
}

// formal: blocked — Convert a binding version to a signed BSON integer or preserve the field-specific range refusal. | BSON error conversion | cma-kit-mongo integer::signed_value proves the range and value. The remaining wrapper renders the field name through Rust format! and constructs the legacy SandboxStoreError. | binding_documents::binding_document_preserves_typed_bson_and_refusal_priority
pub fn integer(value: u64) -> Result<i64, SandboxStoreError> {
    signed(value, "binding version").map_err(SandboxStoreError::Corrupt)
}
