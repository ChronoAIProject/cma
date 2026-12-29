use super::*;
use crate::store::sandbox_mongo::{read_record, record_bson, signed};

pub(super) fn binding_document(value: &ProviderBinding) -> Result<Document, SandboxStoreError> {
    value.validate().map_err(SandboxStoreError::Corrupt)?;
    Ok(
        doc! {"_id": &value.binding_id, "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": integer(value.revision)?, "generation": integer(value.generation)?,
        "pending": binding_has_work(value), "record": record_bson(value).map_err(SandboxStoreError::Corrupt)?},
    )
}

pub(super) fn read_binding(doc: Document) -> Result<ProviderBinding, SandboxStoreError> {
    let value = binding_record(&doc)?;
    reset::read_state_for(&value, &doc)?;
    Ok(value)
}

pub(super) fn binding_record(doc: &Document) -> Result<ProviderBinding, SandboxStoreError> {
    let value: ProviderBinding = read_record(doc).map_err(SandboxStoreError::Corrupt)?;
    value.validate().map_err(SandboxStoreError::Corrupt)?;
    if doc.get_str("_id").ok() != Some(value.binding_id.as_str())
        || doc.get_i64("revision").ok() != Some(integer(value.revision)?)
        || doc.get_i64("generation").ok() != Some(integer(value.generation)?)
        || doc.get_bool("pending").ok() != Some(binding_has_work(&value))
    {
        return Err(SandboxStoreError::Corrupt(
            "binding index disagrees with its record".into(),
        ));
    }
    Ok(value)
}

pub(in crate::store) fn conversation_document(
    value: &BindingConversation,
) -> Result<Document, SandboxStoreError> {
    value.validate().map_err(SandboxStoreError::Corrupt)?;
    Ok(
        doc! {"_id": conversation_storage_key(value), "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "binding_id": &value.binding_id, "generation": integer(value.generation)?, "conversation_id": &value.conversation_id,
        "revision": integer(value.revision)?, "pending": conversation_has_work(value),
        "record": record_bson(value).map_err(SandboxStoreError::Corrupt)?},
    )
}

pub(super) fn read_conversation(doc: Document) -> Result<BindingConversation, SandboxStoreError> {
    let value: BindingConversation = read_record(&doc).map_err(SandboxStoreError::Corrupt)?;
    value.validate().map_err(SandboxStoreError::Corrupt)?;
    if doc.get_str("_id").ok() != Some(conversation_storage_key(&value).as_str())
        || doc.get_str("binding_id").ok() != Some(value.binding_id.as_str())
        || doc.get_str("conversation_id").ok() != Some(value.conversation_id.as_str())
        || doc.get_i64("revision").ok() != Some(integer(value.revision)?)
        || doc.get_i64("generation").ok() != Some(integer(value.generation)?)
        || doc.get_bool("pending").ok() != Some(conversation_has_work(&value))
    {
        return Err(SandboxStoreError::Corrupt(
            "conversation index disagrees with its record".into(),
        ));
    }
    Ok(value)
}

pub(super) fn integer(value: u64) -> Result<i64, SandboxStoreError> {
    signed(value, "binding version").map_err(SandboxStoreError::Corrupt)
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
        assert!(row.get_bool("pending").unwrap());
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
