use cma_operation_runner::fenced_timeout::provision_reserved_home_release::{
    provision_reserved_home_release, ReservedHomeAction as Action,
    ReservedHomeObservation as Observation,
};
use cma_sandbox_contract::released_runtime::ReleasedRuntime;

#[test]
fn reserved_home_waits_for_the_original_release_or_refreshes() {
    let released = ReleasedRuntime {
        revision: 9,
        agent: "original agent image".into(),
        machine: Some("original machine image".into()),
        lane_revisions: None,
    };
    let source = 58;
    let canary = 3;
    let step = provision_reserved_home_release::<&str, u32, u16, &str, &str>;

    assert_eq!(
        step(Observation::Start {
            has_home: true,
            request: "request"
        }),
        Action::Keep,
    );
    assert_eq!(
        step(Observation::Start {
            has_home: false,
            request: "request"
        }),
        Action::CheckPlacement("request"),
    );
    assert_eq!(
        step(Observation::Placement("request", Ok(()))),
        Action::Reserve("request"),
    );
    assert_eq!(
        step(Observation::Placement("request", Err("lost placement"))),
        Action::Refuse("lost placement"),
    );
    assert_eq!(
        step(Observation::Reserved {
            home: Err("reservation failed"),
            requires_current: true,
            canary: None,
            source: Some(&source),
            release: Some(&released),
        }),
        Action::Refuse("reservation failed"),
    );

    for (required, canary, authority, release) in [
        (false, None, Some(&source), Some(&released)),
        (true, Some(&canary), Some(&source), Some(&released)),
        (true, None, None, Some(&released)),
        (true, None, Some(&source), None),
    ] {
        assert_eq!(
            step(Observation::Reserved {
                home: Ok("reserved Home"),
                requires_current: required,
                canary,
                source: authority,
                release,
            }),
            Action::Save("reserved Home", None),
        );
    }
    match step(Observation::Reserved {
        home: Ok("reserved Home"),
        requires_current: true,
        canary: None,
        source: Some(&source),
        release: Some(&released),
    }) {
        Action::CheckCurrent("reserved Home", actual_source, actual_release) => {
            assert!(std::ptr::eq(actual_source, &source));
            assert!(std::ptr::eq(actual_release, &released));
        }
        other => panic!("expected the original release check, got {other:?}"),
    }
    match step(Observation::Current {
        home: "reserved Home",
        source: &source,
        release: &released,
        result: Ok(()),
    }) {
        Action::Save("reserved Home", Some(witness)) => assert!(std::ptr::eq(witness, &released)),
        other => panic!("expected the original save witness, got {other:?}"),
    }
    assert_eq!(
        step(Observation::Current {
            home: "reserved Home",
            source: &source,
            release: &released,
            result: Err("stale"),
        }),
        Action::Refresh(&source),
    );
}
