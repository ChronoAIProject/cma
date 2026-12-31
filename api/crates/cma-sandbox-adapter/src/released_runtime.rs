//! Static deployment release policy and image metadata.

use std::collections::BTreeMap;

use cma_runtime_wire::{
    capabilities::RUNTIME_CONTRACT_LABEL,
    runtime::RuntimeImage,
    runtime_bootstrap::{RUNTIME_BOOTSTRAP_LABEL, RUNTIME_HOME_LAYOUT_LABEL},
    runtime_versions::RUNTIME_CONTRACT_VERSION,
};
use cma_sandbox_contract::released_runtime::{
    ReleasedLaneRevisions, ReleasedRuntime, ReleasedRuntimeSource, StaleReleasedRuntime,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("released_runtime_spec.rs");

/// Resolve a held release lane to its deployment-owned runtime image.
pub trait ReleasedRuntimeImage {
    fn image(&self, uri: &str) -> Option<RuntimeImage>;
}

impl ReleasedRuntimeImage for ReleasedRuntime {
    // formal: core — Only a URI from the held release receives deployment labels. | Owned string construction | Compare the exact candidate and both held lanes before rendering the admitted URI. | released_runtime::release_uri_admitted
    fn image(&self, uri: &str) -> Option<RuntimeImage> {
        release_uri_admitted(&self.agent, self.machine.as_deref(), uri)
            .then(|| released_image(uri.to_owned()))
    }
}

/// Metadata for a deployment-owned, pinned CMA runtime image; never a user
/// image. Cold allocation and administered warm pools use the same contract.
// formal: core — Render the exact held URI and all three manifest labels. | BTreeMap collection | Render all entries from the fixed release image plan. | released_runtime::released_image_plan
pub fn released_image(uri: String) -> RuntimeImage {
    let plan = released_image_plan(
        uri,
        [
            RUNTIME_CONTRACT_LABEL,
            RUNTIME_BOOTSTRAP_LABEL,
            RUNTIME_HOME_LAYOUT_LABEL,
        ],
        RUNTIME_CONTRACT_VERSION,
    );
    RuntimeImage {
        uri: plan.uri,
        labels: BTreeMap::from(plan.labels.map(|(key, value)| (key.into(), value.into()))),
    }
}

/// The deployment's configured pins. They never change for the process.
#[derive(Debug, Clone)]
pub struct PinnedReleasedRuntime(ReleasedRuntime);

impl PinnedReleasedRuntime {
    // formal: core — Capture both supplied lanes of the immutable deployment release. | Into<String> | Convert the original agent input once and use the exact static release plan. | released_runtime::static_release
    pub fn new(agent: impl Into<String>, machine: Option<String>) -> Self {
        Self(static_release(agent.into(), machine))
    }
}

impl ReleasedRuntimeSource for PinnedReleasedRuntime {
    // formal: core — Return an owned copy of each held release coordinate. | Owned string cloning | Copy the exact fields of the held snapshot plan into the value returned by the source. | released_runtime::released_snapshot
    fn snapshot(&self) -> ReleasedRuntime {
        let plan = released_snapshot(&self.0);
        ReleasedRuntime {
            revision: plan.revision,
            agent: plan.agent.to_owned(),
            machine: plan.machine.map(str::to_owned),
            lane_revisions: plan.lane_revisions,
        }
    }

    // formal: core — Admit only the complete captured deployment release identity. | Trait dispatch | Return stale for the complement of the proved full snapshot comparison. | released_runtime::same_released_runtime
    fn require_current(&self, released: &ReleasedRuntime) -> Result<(), StaleReleasedRuntime> {
        if same_released_runtime(released, &self.0) {
            Ok(())
        } else {
            Err(StaleReleasedRuntime)
        }
    }
}

// Rule — Match the candidate against both captured runtime image lanes.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    ensures release_uri_rule(agent, machine, uri, admitted),
))]
pub fn release_uri_admitted(agent: &str, machine: Option<&str>, uri: &str) -> bool {
    agent == uri
        || match machine {
            Some(machine) => machine == uri,
            None => false,
        }
}

// Rule — Store both supplied static pins with no durable release revision.
#[cfg_attr(verus_keep_ghost, verus_spec(release =>
    ensures static_release_rule(agent, machine, release),
))]
pub fn static_release(agent: String, machine: Option<String>) -> ReleasedRuntime {
    ReleasedRuntime {
        revision: 0,
        agent,
        machine,
        lane_revisions: None,
    }
}

// Rule — Match each original release coordinate and both optional lane revisions.
#[cfg_attr(verus_keep_ghost, verus_spec(current =>
    ensures current_release_rule(left, right, current),
))]
pub fn same_released_runtime(left: &ReleasedRuntime, right: &ReleasedRuntime) -> bool {
    left.revision == right.revision
        && left.agent.as_str() == right.agent.as_str()
        && match (&left.machine, &right.machine) {
            (Some(left), Some(right)) => left.as_str() == right.as_str(),
            (None, None) => true,
            _ => false,
        }
        && match (&left.lane_revisions, &right.lane_revisions) {
            (Some(left), Some(right)) => left.agent == right.agent && left.machine == right.machine,
            (None, None) => true,
            _ => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReleasedImagePlan<'a> {
    pub uri: String,
    pub labels: [(&'a str, &'a str); 3],
}

// Rule — Keep the full original URI and plan the complete manifest ABI label map.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures released_image_plan_rule(uri, keys, version, plan)))]
pub fn released_image_plan<'a>(
    uri: String,
    keys: [&'a str; 3],
    version: &'a str,
) -> ReleasedImagePlan<'a> {
    ReleasedImagePlan {
        uri,
        labels: [(keys[0], version), (keys[1], "1"), (keys[2], "2")],
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReleasedSnapshot<'a> {
    pub revision: u64,
    pub agent: &'a str,
    pub machine: Option<&'a str>,
    pub lane_revisions: Option<ReleasedLaneRevisions>,
}

// Rule — Read every held release coordinate before cloning the snapshot.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures released_snapshot_rule(release, plan)))]
pub fn released_snapshot(release: &ReleasedRuntime) -> ReleasedSnapshot<'_> {
    ReleasedSnapshot {
        revision: release.revision,
        agent: release.agent.as_str(),
        machine: match &release.machine {
            Some(machine) => Some(machine.as_str()),
            None => None,
        },
        lane_revisions: release.lane_revisions,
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
