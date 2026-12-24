//! Definitions that move to `cma-auth`.

use super::*;

pub(super) fn corrupt() -> SandboxStoreError {
    SandboxStoreError::Corrupt("channel usage document or index is inconsistent".into())
}

pub(in crate::store) fn read_event(
    document: &Document,
) -> Result<ChannelUsageEvent, SandboxStoreError> {
    let event: ChannelUsageEvent = read_record(document).map_err(|_| corrupt())?;
    let expected = event_document(&event)?;
    if expected
        .iter()
        .any(|(key, value)| key != "record" && document.get(key) != Some(value))
        || document.contains_key("binding_id") != expected.contains_key("binding_id")
    {
        return Err(corrupt());
    }
    Ok(event)
}

pub(in super::super) fn state_document(
    stored: &StoredAgentChannelUsage,
) -> Result<Document, SandboxStoreError> {
    stored.state.validate()?;
    if stored.state.revision == 0 {
        return Err(corrupt());
    }
    Ok(doc! {
        "_id":stored.state.creation.agent_id.as_str(), "document_schema_version":DOCUMENT_SCHEMA_VERSION,
        "revision":stored.state.revision as i64, "active":stored.state.summary().active,
        "record":record_bson(stored).map_err(|_| corrupt())?,
    })
}

pub(in crate::store) fn read_state(
    document: &Document,
) -> Result<StoredAgentChannelUsage, SandboxStoreError> {
    let stored = read_record(document).map_err(|_| corrupt())?;
    let expected = state_document(&stored)?;
    if expected
        .iter()
        .any(|(key, value)| key != "record" && document.get(key) != Some(value))
    {
        return Err(corrupt());
    }
    Ok(stored)
}
