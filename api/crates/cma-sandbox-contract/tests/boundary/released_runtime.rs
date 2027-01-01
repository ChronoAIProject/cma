use cma_sandbox_contract::released_runtime::{
    PinnedReleasedRuntime, ReleasedLaneRevisions, ReleasedRuntimeSource, StaleReleasedRuntime,
};

#[test]
fn release_matches_both_pins_and_refuses_stale_revision() {
    let agent = "fixture-agent";
    let machine = "fixture-machine";
    let source = PinnedReleasedRuntime::new(agent, Some(machine.into()));
    let mut release = source.snapshot();
    for uri in [agent, machine] {
        let image = release.image(uri).unwrap();
        assert_eq!(image.uri, uri);
        assert_eq!(image.labels.len(), 3);
        assert_eq!(image.labels["dev.chrono.cma.runtime-contract"], "4");
        assert_eq!(image.labels["dev.chrono.cma.runtime-bootstrap"], "1");
        assert_eq!(image.labels["dev.chrono.cma.home-layout"], "2");
    }
    assert!(release.image("fixture-foreign").is_none());
    assert!(PinnedReleasedRuntime::new(agent, None).snapshot().image(machine).is_none());
    assert_eq!(source.require_current(&release), Ok(()));
    release.lane_revisions = Some(ReleasedLaneRevisions { agent: 0, machine: None });
    assert_eq!(source.require_current(&release), Err(StaleReleasedRuntime));
}
