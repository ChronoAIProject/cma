use cma_operation_runner::fenced_timeout::image_provider_rules::{
    image_provider_replay, image_provider_replay_scope, image_takeover_anchor,
    image_takeover_original, image_takeover_original_read, image_takeover_receiver,
    image_takeover_recovery, image_takeover_source, ImageProviderReplayLeg as Leg,
    ImageProviderReplayRead as Read, ImageProviderReplayStep as Step, ImageTakeoverDispatch,
    ImageTakeoverHome, ImageTakeoverOriginalRead, ImageTakeoverReceiver, ImageTakeoverSource,
};
use cma_operation_runner::fenced_timeout::Confirmed;
use cma_sandbox_domain::{lease::OpExecPhase, runtime_binding::RuntimeBinding};

#[test]
fn rollback_replay_preserves_anchor_priority_and_exact_permit() {
    assert!(matches!(
        image_provider_replay::<u64>(Read::Start(OpExecPhase::Executing)),
        Step::ReadExecutingTarget
    ));
    assert!(matches!(
        image_provider_replay::<u64>(Read::Start(OpExecPhase::FencingRollback)),
        Step::ReadAnchorReservation
    ));
    assert!(matches!(
        image_provider_replay::<u64>(Read::AnchorReservation { present: true }),
        Step::ReadAnchorPermit
    ));
    assert!(matches!(
        image_provider_replay::<u64>(Read::AnchorReservation { present: false }),
        Step::ReadRollbackTarget
    ));
    for observed in [
        Confirmed::Applied(None),
        Confirmed::Replayed(None),
        Confirmed::StaleFence,
        Confirmed::Superseded,
    ] {
        assert!(matches!(
            image_provider_replay::<u64>(Read::AnchorPermit(observed)),
            Step::ReadRollbackTarget
        ));
        assert!(matches!(
            image_provider_replay::<u64>(Read::TargetPermit(observed)),
            Step::Done(None)
        ));
    }
    for observed in [
        Confirmed::Applied(Some(73u64)),
        Confirmed::Replayed(Some(73)),
    ] {
        assert!(matches!(
            image_provider_replay(Read::AnchorPermit(observed)),
            Step::Done(Some((Leg::Anchor, 73)))
        ));
        assert!(matches!(
            image_provider_replay(Read::TargetPermit(observed)),
            Step::Done(Some((Leg::Target, 73)))
        ));
    }
}

#[test]
fn permit_replay_rejects_another_effect_key() {
    let permit = String::from("retained launch evidence");
    let stored_key = String::from("start_anchor");
    let replay = Some((stored_key.as_str(), &permit));
    let selected = image_provider_replay_scope(replay, "start_anchor").unwrap();
    assert!(std::ptr::eq(selected, &permit));
    assert!(image_provider_replay_scope(replay, "start_target").is_none());
    assert!(image_provider_replay_scope::<String>(None, "start_anchor").is_none());
}

fn original_binding() -> RuntimeBinding {
    RuntimeBinding {
        boot_id: Some("original-boot".into()),
        runtime_id: "retained-runtime".into(),
        runtime_version: "original-image".into(),
        provision_generation: Some(10),
        bound_at: "earlier".into(),
    }
}

#[test]
fn takeover_checks_the_original_binding() {
    let original = original_binding();
    let wrong_bind_time = RuntimeBinding {
        bound_at: "later".into(),
        ..original.clone()
    };
    let missing_boot = RuntimeBinding {
        boot_id: None,
        ..original.clone()
    };
    assert!(image_takeover_original(Some(&original), &original));
    assert!(!image_takeover_original(Some(&wrong_bind_time), &original));
    assert!(!image_takeover_original(None, &original));
    assert!(matches!(
        image_takeover_source(Some(&original), Some(&wrong_bind_time), &original),
        ImageTakeoverSource::Original
    ));
    assert!(matches!(
        image_takeover_source(Some(&wrong_bind_time), Some(&original), &original),
        ImageTakeoverSource::Refused
    ));
    assert!(matches!(
        image_takeover_source(Some(&missing_boot), None, &missing_boot),
        ImageTakeoverSource::Refused
    ));
    assert!(matches!(
        image_takeover_source(None, Some(&original), &original),
        ImageTakeoverSource::ReadRecovery
    ));
    assert!(matches!(
        image_takeover_source(None, Some(&wrong_bind_time), &original),
        ImageTakeoverSource::Refused
    ));
    assert!(!image_takeover_recovery::<u8>(None));
    assert!(!image_takeover_recovery(Some(Err(7u8))));
    assert!(image_takeover_recovery::<u8>(Some(Ok(()))));
}

#[test]
fn takeover_needs_exact_home_and_new_boot() {
    let original = original_binding();
    let dispatch = ImageTakeoverDispatch {
        handle: "retained-runtime",
        sandbox: "sandbox",
        home: "home",
        boot: "new-boot",
        generation: 11,
    };
    let check = |dispatch: &_, generation, home| {
        image_takeover_receiver(true, &original, "sandbox", generation, dispatch, home)
    };
    assert!(matches!(
        check(&dispatch, Some(11), ImageTakeoverHome::Unread),
        ImageTakeoverReceiver::ReadHome
    ));
    assert!(matches!(
        check(&dispatch, None, ImageTakeoverHome::Unread),
        ImageTakeoverReceiver::Refused
    ));
    assert!(matches!(
        check(
            &dispatch,
            Some(11),
            ImageTakeoverHome::Observed(Some("home"))
        ),
        ImageTakeoverReceiver::Grant
    ));
    assert!(matches!(
        check(
            &dispatch,
            Some(10),
            ImageTakeoverHome::Observed(Some("home"))
        ),
        ImageTakeoverReceiver::Refused
    ));
    assert!(matches!(
        check(
            &dispatch,
            Some(11),
            ImageTakeoverHome::Observed(Some("other-home"))
        ),
        ImageTakeoverReceiver::Refused
    ));
    assert!(matches!(
        check(&dispatch, Some(11), ImageTakeoverHome::Observed(None)),
        ImageTakeoverReceiver::Refused
    ));
    for changed in [
        ImageTakeoverDispatch {
            handle: "other-runtime",
            ..dispatch
        },
        ImageTakeoverDispatch {
            sandbox: "other-sandbox",
            ..dispatch
        },
        ImageTakeoverDispatch {
            boot: "original-boot",
            ..dispatch
        },
    ] {
        assert!(matches!(
            check(
                &changed,
                Some(11),
                ImageTakeoverHome::Observed(Some("home"))
            ),
            ImageTakeoverReceiver::Refused
        ));
    }
}

#[test]
fn takeover_requires_a_replayed_absence() {
    assert!(image_takeover_original_read::<u8>(
        ImageTakeoverOriginalRead::Anchor(None)
    ));
    assert!(!image_takeover_original_read(
        ImageTakeoverOriginalRead::Anchor(Some(7u8))
    ));
    for observed in [
        Confirmed::Applied(None),
        Confirmed::StaleFence,
        Confirmed::Superseded,
        Confirmed::Replayed(Some(3)),
    ] {
        assert!(!image_takeover_original_read(
            ImageTakeoverOriginalRead::Launch(observed)
        ));
    }
    assert!(image_takeover_original_read::<u8>(
        ImageTakeoverOriginalRead::Launch(Confirmed::Replayed(None))
    ));
    assert_eq!(image_takeover_anchor(7, Some((7, 42))), Some(42));
    assert_eq!(image_takeover_anchor(7, Some((8, 42))), None);
    assert_eq!(image_takeover_anchor::<i64>(7, None), None);
}
