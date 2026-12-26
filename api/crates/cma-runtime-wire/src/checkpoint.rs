//! Stored archive metadata shared with offline provider snapshot export.

use serde::{Deserialize, Serialize};

/// Historical writer state retained in stored archive receipts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WriterState {
    Resumed,
    Held,
}

/// Metadata for an immutable archive produced by an offline disk export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckpointReceipt {
    pub epoch: u64,
    pub object_reference: String,
    pub sha256: String,
    pub writers: WriterState,
}
