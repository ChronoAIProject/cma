use cma_sandbox_ops::worker::home::retain_home_observation;

#[test]
fn retained_observation_rule() {
    let (mut before, _) = super::runtime_authority_fixture();
    let mut observed = before.clone();
    observed.revision += 1;
    let allocated = observed.lifecycle.home.clone();
    before.lifecycle.home.as_mut().unwrap().receipt = None;

    assert!(retain_home_observation(
        observed.clone(),
        before.lifecycle.home.clone(),
        before.clone()
    )
    .is_none());
    let mut concurrent = before.clone();
    concurrent.revision = 9;
    concurrent.last_activity_at = "2026-09-05T00:00:05Z".into();
    concurrent
        .updated_at
        .clone_from(&concurrent.last_activity_at);
    let mut expected = concurrent.clone();
    expected.lifecycle.home = allocated;
    assert_eq!(
        retain_home_observation(
            observed.clone(),
            before.lifecycle.home.clone(),
            concurrent.clone()
        ),
        Some(expected)
    );
    concurrent.owner = layer2_core::SubjectId("other-owner".into());
    assert!(retain_home_observation(observed, before.lifecycle.home.clone(), concurrent).is_none());
}
