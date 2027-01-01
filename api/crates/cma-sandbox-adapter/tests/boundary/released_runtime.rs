use std::collections::BTreeMap;

use cma_runtime_wire::runtime_versions::RUNTIME_CONTRACT_VERSION;
use cma_sandbox_adapter::released_runtime::{
    released_image, same_released_runtime, PinnedReleasedRuntime, ReleasedRuntimeImage,
};
use cma_sandbox_contract::released_runtime::{
    ReleasedLaneRevisions, ReleasedRuntime, ReleasedRuntimeSource, StaleReleasedRuntime,
};

#[test]
fn release_admits_only_either_exact_captured_lane() {
    let release =
        PinnedReleasedRuntime::new("repo@sha256:a", Some("repo@sha256:m".into())).snapshot();
    assert_eq!(
        release.image("repo@sha256:a"),
        Some(released_image("repo@sha256:a".into()))
    );
    assert_eq!(
        release.image("repo@sha256:m"),
        Some(released_image("repo@sha256:m".into()))
    );
    assert_eq!(release.image("repo@sha256:M"), None);
    let agent_only = PinnedReleasedRuntime::new("repo@sha256:a", None).snapshot();
    assert_eq!(agent_only.image("repo@sha256:m"), None);
    assert_eq!(
        agent_only.image("repo@sha256:a"),
        Some(released_image("repo@sha256:a".into()))
    );
}

#[test]
fn release_image_preserves_the_full_uri_and_all_three_labels() {
    let image = released_image("registry.example:5000/nested/repo@sha256:abcd".into());
    assert_eq!(image.uri, "registry.example:5000/nested/repo@sha256:abcd");
    assert_eq!(
        image.labels,
        BTreeMap::from([
            (
                "dev.chrono.cma.runtime-contract".into(),
                RUNTIME_CONTRACT_VERSION.into()
            ),
            ("dev.chrono.cma.runtime-bootstrap".into(), "1".into()),
            ("dev.chrono.cma.home-layout".into(), "2".into()),
        ])
    );
}

#[test]
fn release_identity_keeps_both_lane_revisions_and_matches_the_stale_refusal() {
    let pinned = PinnedReleasedRuntime::new("repo@sha256:a", Some("repo@sha256:m".into()));
    let captured = pinned.snapshot();
    assert_eq!(
        captured,
        ReleasedRuntime {
            revision: 0,
            agent: "repo@sha256:a".into(),
            machine: Some("repo@sha256:m".into()),
            lane_revisions: None,
        }
    );
    assert_eq!(pinned.require_current(&captured), Ok(()));
    let durable = ReleasedRuntime {
        lane_revisions: Some(ReleasedLaneRevisions {
            agent: 4,
            machine: Some(7),
        }),
        ..captured
    };
    assert_eq!(pinned.require_current(&durable), Err(StaleReleasedRuntime));
    assert!(same_released_runtime(&durable, &durable.clone()));
    for changed in [
        ReleasedLaneRevisions {
            agent: 5,
            machine: Some(7),
        },
        ReleasedLaneRevisions {
            agent: 4,
            machine: Some(8),
        },
        ReleasedLaneRevisions {
            agent: 4,
            machine: None,
        },
    ] {
        assert!(!same_released_runtime(
            &durable,
            &ReleasedRuntime {
                lane_revisions: Some(changed),
                ..durable.clone()
            }
        ));
    }
}
