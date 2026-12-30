//! Decode the shared schema and apply the retained binding document codecs.
use super::{BindingConversation, ProviderBinding, SandboxStoreError, DOCUMENT_SCHEMA_VERSION};
use crate::store::sandbox_mongo::read_record;
pub(super) use cma_core_store::binding_version::integer;
use mongodb::bson::Document;

pub(super) fn binding_document(value: &ProviderBinding) -> Result<Document, SandboxStoreError> {
    cma_gateway::binding_documents::binding_document(value, DOCUMENT_SCHEMA_VERSION)
}

pub(super) fn read_binding(doc: Document) -> Result<ProviderBinding, SandboxStoreError> {
    let value = binding_record(&doc)?;
    cma_gateway::binding_documents::read_reset_state(&value, &doc)?;
    Ok(value)
}

pub(super) fn binding_record(doc: &Document) -> Result<ProviderBinding, SandboxStoreError> {
    let value = read_record(doc).map_err(SandboxStoreError::Corrupt)?;
    cma_gateway::binding_documents::binding_record(doc, value)
}

pub(in crate::store) fn conversation_document(
    value: &BindingConversation,
) -> Result<Document, SandboxStoreError> {
    cma_gateway::binding_documents::conversation_document(value, DOCUMENT_SCHEMA_VERSION)
}

pub(super) fn read_conversation(doc: Document) -> Result<BindingConversation, SandboxStoreError> {
    let value = read_record(&doc).map_err(SandboxStoreError::Corrupt)?;
    cma_gateway::binding_documents::conversation_record(&doc, value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_binding_index_uses_bson_long_and_exact_record_identity() {
        let value = super::super::binding_fixture();
        let mut row = binding_document(&value).unwrap();
        assert_eq!(row.get_i64("revision").unwrap(), 1);
        assert_eq!(row.get_i64("generation").unwrap(), 1);
        assert!(!row.get_bool("pending").unwrap());
        assert_eq!(binding_record(&row).unwrap(), value);
        row.insert("generation", 1_i32);
        assert!(matches!(
            binding_record(&row),
            Err(SandboxStoreError::Corrupt(reason)) if reason == "binding index disagrees with its record"
        ));
        let mut out_of_range = value;
        out_of_range.revision = 9_223_372_036_854_775_808;
        assert!(matches!(
            binding_document(&out_of_range),
            Err(SandboxStoreError::Corrupt(reason)) if reason == "binding version exceeds the BSON integer range"
        ));
    }
}
