//! The deployment's released default runtime images for new work.
//!
//! An operation that admits new work takes one [`ReleasedRuntime`] snapshot
//! and uses it for every decision it makes, so a Sandbox is never provisioned
//! from one release while its record, pool or update target names another.
//! Work admitted earlier keeps the target it recorded.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use super::{ReleasedLaneRevisions, StaleReleasedRuntime};

/// One consistent view of both lanes' released default images.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleasedRuntime {
    /// Advances whenever either lane's released image changes.
    pub revision: u64,
    /// The pinned agent-lane image (`repository@sha256:…`).
    pub agent: String,
    /// The pinned machine-lane image, when this deployment provides one.
    pub machine: Option<String>,
    /// Independent revisions for transactional admission against either lane.
    /// Static deployment pins have no durable release revision.
    pub lane_revisions: Option<ReleasedLaneRevisions>,
}

/// The authority for new work's default images.
#[async_trait::async_trait]
pub trait ReleasedRuntimeSource: Send + Sync + std::fmt::Debug {
    /// The current release. Take it once per admitted operation.
    fn snapshot(&self) -> ReleasedRuntime;

    /// Confirm a captured snapshot is still the release before admitting work
    /// against it. A replica that missed a change refuses here and retries.
    fn require_current(&self, released: &ReleasedRuntime) -> Result<(), StaleReleasedRuntime>;

    /// A durable fence may discover a change before the background refresh.
    // formal: no decision — The default refresh leaves the source as it is.
    async fn refresh_after_stale(&self) {}
}
