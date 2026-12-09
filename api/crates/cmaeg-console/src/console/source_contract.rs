//! Console source-change availability and results.

use cmaeg_core::channel::SourceId;

/// Whether the console may offer source changes now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceAvailability {
    /// Attach and detach are offered.
    Available,
    /// The operator has `CMAEG_DYNAMIC_SOURCES_ENABLED` off.
    Disabled,
    /// This image has no record-keyed source mutations yet.
    NotYetAvailable,
}

/// A completed attach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attached {
    /// The attached source's slot.
    pub source_id: SourceId,
    /// The channel's version after the write.
    pub version: u64,
}

/// Why a source change was not made. Every refusal is made before any
/// write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceChangeError {
    NotYetAvailable,
    Disabled,
    /// Management refused the request at `pointer` with a fixed message.
    Invalid {
        pointer: String,
        message: String,
    },
    /// The channel changed since the owner's page was loaded.
    Conflict,
    /// The source is the channel's default reply source.
    DefaultReplyInUse,
    /// No such channel or source for this owner.
    NotFound,
    /// CMA or the gateway could not complete the change now.
    Unavailable,
}
