verus! {

pub open spec fn confirmed_image_launch<P>(observed: Confirmed<Option<P>>) -> Option<P> {
    match observed {
        Confirmed::Applied(permit) | Confirmed::Replayed(permit) => permit,
        Confirmed::StaleFence | Confirmed::Superseded => None,
    }
}

pub open spec fn image_provider_replay_result<P>(
    read: ImageProviderReplayRead<P>,
    step: ImageProviderReplayStep<P>,
) -> bool {
    match read {
        ImageProviderReplayRead::Start(phase) => {
            &&& (phase is Executing ==> step is ReadExecutingTarget)
            &&& (phase is FencingRollback ==> step is ReadAnchorReservation)
        },
        ImageProviderReplayRead::AnchorReservation { present } => {
            &&& (present ==> step is ReadAnchorPermit)
            &&& (!present ==> step is ReadRollbackTarget)
        },
        ImageProviderReplayRead::AnchorPermit(observed) =>
            if let Some(permit) = confirmed_image_launch(observed) {
                step == ImageProviderReplayStep::Done(Some((ImageProviderReplayLeg::Anchor, permit)))
            } else {
                step is ReadRollbackTarget
            },
        ImageProviderReplayRead::TargetPermit(observed) =>
            if let Some(permit) = confirmed_image_launch(observed) {
                step == ImageProviderReplayStep::Done(Some((ImageProviderReplayLeg::Target, permit)))
            } else {
                step == ImageProviderReplayStep::Done(None)
            },
    }
}

pub open spec fn image_provider_replay_scope_result<P>(
    replay: Option<(&str, &P)>,
    expected: &str,
    result: Option<&P>,
) -> bool {
    match replay {
        Some((key, original)) if key@ == expected@ => result == Some(original),
        _ => result is None,
    }
}

}
