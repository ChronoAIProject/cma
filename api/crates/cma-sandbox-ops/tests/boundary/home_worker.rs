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

#[tokio::test]
async fn cold_home_confirm_observes_only_the_selected_writes() {
    use std::cell::RefCell;

    use cma_sandbox_ops::worker::home::{
        cold_home_publish_result, confirm_cold_home_dispatch, ColdHomeWrite,
        ColdHomeWriteRefusal::{CustodyLost, Retry},
    };
    use ColdHomeWrite::{Applied, StaleFence, StoreError, Superseded};

    for (write, expected) in [
        (Applied, Ok(())),
        (StaleFence, Err(CustodyLost)),
        (Superseded, Err(Retry)),
        (StoreError, Err(Retry)),
    ] {
        assert_eq!(cold_home_publish_result(write), expected);
    }
    for (use_journal, begin, plain, expected, order) in [
        (false, StoreError, Applied, Ok(false), &["plain"][..]),
        (
            false,
            StoreError,
            StaleFence,
            Err(CustodyLost),
            &["plain"][..],
        ),
        (true, Applied, StoreError, Ok(true), &["journal"][..]),
        (
            true,
            StaleFence,
            Applied,
            Ok(false),
            &["journal", "plain"][..],
        ),
        (
            true,
            Superseded,
            StoreError,
            Err(Retry),
            &["journal", "plain"][..],
        ),
        (true, StoreError, Applied, Err(Retry), &["journal"][..]),
    ] {
        let reads = RefCell::new(Vec::new());
        let actual = confirm_cold_home_dispatch(
            use_journal,
            async {
                reads.borrow_mut().push("journal");
                begin
            },
            async {
                reads.borrow_mut().push("plain");
                plain
            },
        )
        .await;
        assert_eq!(actual, expected);
        assert_eq!(reads.into_inner(), order);
    }
}
