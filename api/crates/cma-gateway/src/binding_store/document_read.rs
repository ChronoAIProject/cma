//! Read retained binding aggregates through the supplied schema decoder.
use crate::binding_documents::{binding_record, conversation_record, read_reset_state};
use layer2_core::sandbox::{
    binding::{BindingConversation, ProviderBinding},
    store::SandboxStoreError,
};
use mongodb::bson::Document;

// formal: core — Decode the aggregate and check the indexed evidence before reading its retained reset state. | rules::binding_index::check_index
pub fn read_binding_document(
    document: &Document,
    decode: fn(&Document) -> Result<ProviderBinding, String>,
) -> Result<ProviderBinding, SandboxStoreError> {
    let value = read_binding_record(document, decode)?;
    read_reset_state(&value, document)?;
    Ok(value)
}

// formal: core — Carry the Serde decoder result into the checked binding index adapter. | rules::binding_index::check_index
pub fn read_binding_record(
    document: &Document,
    decode: fn(&Document) -> Result<ProviderBinding, String>,
) -> Result<ProviderBinding, SandboxStoreError> {
    let value = decode(document).map_err(SandboxStoreError::Corrupt)?;
    binding_record(document, value)
}

// formal: core — Carry the Serde decoder result into the checked conversation index adapter. | rules::binding_index::check_index
pub fn read_conversation_record(
    document: &Document,
    decode: fn(&Document) -> Result<BindingConversation, String>,
) -> Result<BindingConversation, SandboxStoreError> {
    let value = decode(document).map_err(SandboxStoreError::Corrupt)?;
    conversation_record(document, value)
}
