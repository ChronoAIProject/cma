#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use serde::{Deserialize, Serialize};

/// An immutable, separately authorized stored object; never a fetch URL or key.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentAttachmentReference {
    pub id: String,
    pub sha256: String,
    pub media_type: String,
    pub size_bytes: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(
        rename = "AgentContent",
        tag = "type",
        rename_all = "snake_case",
        deny_unknown_fields
    )
)]
pub enum AgentContent<Context = super::ExternalEventContext> {
    Text { text: String },
    ExternalEvent { context: Context },
    Attachment { reference: AgentAttachmentReference },
}
