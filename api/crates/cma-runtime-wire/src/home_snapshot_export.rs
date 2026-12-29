use serde::{Deserialize, Serialize};
pub const MAX_SNAPSHOT_EXPORT_CONVERSATIONS: usize = 256;

/// Read the signed Unix seconds from a provider capture timestamp. The caller
/// keeps the original timestamp spelling in the export authority.
// formal: blocked — Decode the provider timestamp and project its signed Unix seconds. | jiff and serde | The timestamp grammar belongs to the pinned timestamp decoder used by Kubernetes Time. | snapshot_capture_timestamp_preserves_seconds_and_rejects_invalid_spelling
pub fn parse_capture_seconds(value: &str) -> Option<i64> {
    let timestamp: jiff::Timestamp =
        serde_json::from_value(serde_json::Value::String(value.to_owned())).ok()?;
    Some(timestamp.as_second())
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeSnapshotConversationIdentity {
    pub agent_id: String,
    pub conversation_id: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeSnapshotExportConversation {
    pub identity: HomeSnapshotConversationIdentity,
    pub archive_sha256: String,
}
