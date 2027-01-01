use cma_sandbox_ops::worker::home::retain_home_observation;

#[test]
fn home_observation_rule() {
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

#[tokio::test]
async fn cold_home_journal_previews_only_unassigned_homes() {
    use std::cell::Cell;

    use cma_sandbox_ops::worker::home::select_cold_home_journal;

    let previews = Cell::new(0);
    for (journal, home, capability, expected, expected_previews) in [
        (true, false, Ok(("unused", false)), Ok((true, None)), 0),
        (true, true, Err("must skip preview"), Ok((true, None)), 0),
        (false, true, Err("must skip preview"), Ok((false, None)), 0),
        (
            false,
            false,
            Ok(("first preview", true)),
            Ok((true, Some("first preview"))),
            1,
        ),
        (
            false,
            false,
            Ok(("second preview", false)),
            Ok((false, Some("second preview"))),
            2,
        ),
        (
            false,
            false,
            Err("preview unavailable"),
            Err("preview unavailable"),
            3,
        ),
    ] {
        let observed = select_cold_home_journal(journal, home, async {
            previews.set(previews.get() + 1);
            capability
        })
        .await;
        assert_eq!(observed, expected);
        assert_eq!(previews.get(), expected_previews);
    }
}
