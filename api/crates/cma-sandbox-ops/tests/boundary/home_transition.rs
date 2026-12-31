use cma_operation_runner::fenced_timeout::Confirmed;
use cma_sandbox_ops::worker::lifecycle::{
    home_transition::{
        retained_stopped_revision_matches, retained_transition_matches,
        retained_transition_readback,
    },
    home_transition_rules::TransitionPermitStage::{Fresh, Replay},
    support::RetainedEffectError,
};
use layer3_adapter::{
    AdapterError, RuntimeHandle, RuntimeTransitionAction, RuntimeTransitionPermit,
};

#[test]
fn retained_permit_readback_preserves_the_original_dispositions() {
    let expected = RuntimeTransitionPermit {
        runtime: RuntimeHandle::new("runtime"),
        generation: 7,
        controller_uid: "controller".into(),
        resource_version: "41".into(),
        operation_id: "operation".into(),
        action: RuntimeTransitionAction::Resume,
    };
    let altered = [
        RuntimeTransitionPermit {
            runtime: RuntimeHandle::new("other"),
            ..expected.clone()
        },
        RuntimeTransitionPermit {
            generation: 8,
            ..expected.clone()
        },
        RuntimeTransitionPermit {
            controller_uid: "other".into(),
            ..expected.clone()
        },
        RuntimeTransitionPermit {
            resource_version: "42".into(),
            ..expected.clone()
        },
        RuntimeTransitionPermit {
            operation_id: "other".into(),
            ..expected.clone()
        },
        RuntimeTransitionPermit {
            action: RuntimeTransitionAction::Suspend,
            ..expected.clone()
        },
    ];
    assert!(retained_transition_matches(&expected, Some(&expected)));
    assert!(!retained_transition_matches(&expected, None));
    assert!(retained_stopped_revision_matches(
        &expected,
        "controller",
        "41"
    ));
    assert!(!retained_stopped_revision_matches(
        &expected,
        "controller",
        "42"
    ));
    assert!(!retained_stopped_revision_matches(&expected, "other", "41"));
    for stage in [Replay, Fresh] {
        for confirmation in [
            Confirmed::Applied(Some(expected.clone())),
            Confirmed::Replayed(Some(expected.clone())),
        ] {
            assert_eq!(
                retained_transition_readback(stage, &expected, confirmation).unwrap(),
                expected
            );
        }
        for wrong in &altered {
            assert!(!retained_transition_matches(&expected, Some(wrong)));
            assert!(matches!(
                retained_transition_readback(
                    stage,
                    &expected,
                    Confirmed::Replayed(Some(wrong.clone()))
                ),
                Err(RetainedEffectError::CustodyLost)
            ));
        }
        for unconfirmed in [Confirmed::StaleFence, Confirmed::Superseded] {
            assert!(matches!(
                retained_transition_readback(stage, &expected, unconfirmed),
                Err(RetainedEffectError::CustodyLost)
            ));
        }
    }
    for missing in [Confirmed::Applied(None), Confirmed::Replayed(None)] {
        assert!(matches!(
            retained_transition_readback(Fresh, &expected, missing.clone()),
            Err(RetainedEffectError::Adapter(AdapterError::Rejected(message)))
              if message == "retained transition permit is absent after reservation"
        ));
        assert!(matches!(
            retained_transition_readback(Replay, &expected, missing),
            Err(RetainedEffectError::CustodyLost)
        ));
    }
}
