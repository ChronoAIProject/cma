use cma_sandbox_domain::released_lane::ReleasedLane;

#[test]
fn captured_release_never_falls_back_between_lanes() {
    assert_eq!(ReleasedLane::Agent.version_in("a", Some("b")), Some("a"));
    assert_eq!(ReleasedLane::Agent.version_in("", Some("b")), None);
    assert_eq!(ReleasedLane::Machine.version_in("a", Some("b")), Some("b"));
    assert_eq!(ReleasedLane::Machine.version_in("a", Some("")), None);
    assert_eq!(ReleasedLane::Machine.version_in("a", None), None);
}
