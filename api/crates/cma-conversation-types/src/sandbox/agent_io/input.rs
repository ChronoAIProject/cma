use serde::{Deserialize, Serialize};

/// An immutable, separately authorized stored object; never a fetch URL or key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentAttachmentReference {
    pub id: String,
    pub sha256: String,
    pub media_type: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum AgentContent {
    Text {
        text: String,
    },
    ExternalEvent {
        context: super::ExternalEventContext,
    },
    Attachment {
        reference: AgentAttachmentReference,
    },
}
