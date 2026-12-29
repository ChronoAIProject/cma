//! Encode binding MongoDB records and check their indexed identity on readback.
use crate::rules::binding_index::{check_index, IndexCheck};
use cma_kit_mongo::{record_bson, signed};
use layer2_core::sandbox::{
    binding::{
        store::{binding_has_work, conversation_has_work, conversation_storage_key},
        BindingConversation, ProviderBinding,
    },
    store::SandboxStoreError,
};
use mongodb::bson::{doc, Document};

// formal: blocked — Validate the supplied aggregate before converting versions and writing the retained BSON envelope. | binding_documents::binding_document_preserves_typed_bson_and_refusal_priority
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

// formal: blocked — Validate the decoded aggregate before checking the exact index values. | binding_documents::binding_document_preserves_typed_bson_and_refusal_priority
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

// formal: blocked — Validate the supplied conversation before storing its exact partition and version. | binding_documents::binding_conversation_document_preserves_exact_partition_identity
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

// formal: blocked — Validate the decoded conversation before checking its exact partition and version. | binding_documents::binding_conversation_document_preserves_exact_partition_identity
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

// formal: blocked — Use the shared checked integer conversion and wrap its exact corruption text. | binding_documents::binding_document_preserves_typed_bson_and_refusal_priority
pub fn integer(value: u64) -> Result<i64, SandboxStoreError> {
    signed(value, "binding version").map_err(SandboxStoreError::Corrupt)
}
