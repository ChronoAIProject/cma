use cma_operation_runner::fenced_timeout::image_provider_rules::{
    image_provider_replay, image_provider_replay_scope, ImageProviderReplayLeg as Leg,
    ImageProviderReplayRead as Read, ImageProviderReplayStep as Step,
};
use cma_operation_runner::fenced_timeout::Confirmed;
use cma_sandbox_domain::lease::OpExecPhase;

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
