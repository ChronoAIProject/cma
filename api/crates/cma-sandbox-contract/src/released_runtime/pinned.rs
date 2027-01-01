//! The deployment's released default runtime images for new work.
//!
//! An operation that admits new work takes one [`ReleasedRuntime`] snapshot
//! and uses it for every decision it makes, so a Sandbox is never provisioned
//! from one release while its record, pool or update target names another.
//! Work admitted earlier keeps the target it recorded.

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

use cma_runtime_wire::{
    capabilities::RUNTIME_CONTRACT_LABEL,
    runtime::RuntimeImage,
    runtime_bootstrap::{RUNTIME_BOOTSTRAP_LABEL, RUNTIME_HOME_LAYOUT_LABEL},
    runtime_versions::RUNTIME_CONTRACT_VERSION,
};

use super::{ReleasedLaneRevisions, StaleReleasedRuntime};
use crate::released_runtime_rules::{
    released_image_allowed, released_snapshot_matches, ReleaseIdentity,
};

impl ReleasedRuntime {
    /// The deployment-owned image for `uri` when it is one of this release's
    /// lanes, labelled with the runtime contract this build supports.
    // formal: core — Render only an exact original release lane image. | released_runtime_rules::released_image_allowed
    pub fn image(&self, uri: &str) -> Option<RuntimeImage> {
        released_image_allowed(&self.agent, self.machine.as_deref(), uri)
            .then(|| released_image(uri.to_owned()))
    }

    // formal: no decision — Borrow the original release, lane revisions and complete image identities.
    fn identity(&self) -> ReleaseIdentity<'_> {
        ReleaseIdentity {
            revision: self.revision,
            agent: &self.agent,
            machine: self.machine.as_deref(),
            lanes: self
                .lane_revisions
                .map(|lanes| (lanes.agent, lanes.machine)),
        }
    }
}

/// Metadata for a deployment-owned, pinned CMA runtime image; never a user
/// image. Cold allocation and administered warm pools use the same contract.
// formal: no decision — Construct the exact release image and three fixed labels.
pub fn released_image(uri: String) -> RuntimeImage {
    RuntimeImage {
        uri,
        labels: std::collections::BTreeMap::from([
            (
                RUNTIME_CONTRACT_LABEL.into(),
                RUNTIME_CONTRACT_VERSION.to_string(),
            ),
            (RUNTIME_BOOTSTRAP_LABEL.into(), "1".into()),
            (RUNTIME_HOME_LAYOUT_LABEL.into(), "2".into()),
        ]),
    }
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
    // formal: no decision — Preserve the default no-op refresh.
    async fn refresh_after_stale(&self) {}
}

/// The deployment's configured pins. They never change for the process.
#[derive(Debug, Clone)]
pub struct PinnedReleasedRuntime(ReleasedRuntime);

impl PinnedReleasedRuntime {
    // formal: no decision — Store the supplied image pins and the original zero revision.
    pub fn new(agent: impl Into<String>, machine: Option<String>) -> Self {
        Self(ReleasedRuntime {
            revision: 0,
            agent: agent.into(),
            machine,
            lane_revisions: None,
        })
    }
}

impl ReleasedRuntimeSource for PinnedReleasedRuntime {
    // formal: no decision — Copy the original immutable deployment release.
    fn snapshot(&self) -> ReleasedRuntime {
        self.0.clone()
    }

    // formal: core — Accept only the exact pinned release and all its revision evidence. | released_runtime_rules::released_snapshot_matches
    fn require_current(&self, released: &ReleasedRuntime) -> Result<(), StaleReleasedRuntime> {
        if released_snapshot_matches(self.0.identity(), released.identity()) {
            Ok(())
        } else {
            Err(StaleReleasedRuntime)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_release_is_stable_and_refuses_any_other_snapshot() {
        let pinned = PinnedReleasedRuntime::new("repo@sha256:a", Some("machine@sha256:m".into()));
        let first = pinned.snapshot();
        assert_eq!(first, pinned.snapshot());
        assert_eq!(first.revision, 0);
        assert_eq!(pinned.require_current(&first), Ok(()));
        for stale in [
            ReleasedRuntime {
                revision: 1,
                ..first.clone()
            },
            ReleasedRuntime {
                agent: "repo@sha256:b".into(),
                ..first.clone()
            },
            ReleasedRuntime {
                machine: None,
                ..first.clone()
            },
        ] {
            assert_eq!(pinned.require_current(&stale), Err(StaleReleasedRuntime));
        }
    }
}
