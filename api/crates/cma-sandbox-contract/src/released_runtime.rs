/// One consistent view of both lanes' released default images.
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReleasedLaneRevisions {
    pub agent: u64,
    pub machine: Option<u64>,
}

/// The release a caller captured is no longer current. Retry the admission
/// against a fresh snapshot; nothing was admitted against the stale one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the released runtime changed; retry against the current release")]
pub struct StaleReleasedRuntime;
