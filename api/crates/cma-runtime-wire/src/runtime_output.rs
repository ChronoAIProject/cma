use serde::{Deserialize, Serialize};
/// An immutable native output position, scoped again by the durable Agent generation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeOutputSource {
    pub stream_id: String,
    pub cursor: u64,
    pub native_conversation_id: String,
    pub payload_sha256: String,
}
