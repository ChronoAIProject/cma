//! Release resolution stays outside startup and Sandbox request paths.

use async_trait::async_trait;

use crate::released_runtime::ReleasedLane;

#[derive(Debug, PartialEq, Eq)]
pub enum PointerObservation {
    Verified(String),
    Refused { image: String, reason: &'static str },
}

#[derive(Debug, thiserror::Error)]
#[error("released runtime pointer read is unavailable")]
pub struct PointerUnavailable;

/// Each observation resolves a tag once and verifies the exact immutable image.
#[async_trait]
pub trait RuntimePointerSource: Send + Sync {
    async fn observe(
        &self,
        lane: ReleasedLane,
    ) -> Result<Option<PointerObservation>, PointerUnavailable>;
}
