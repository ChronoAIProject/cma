use cma_sandbox_domain::runtime_binding::exact_runtime_binding_fields;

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


pub open spec fn image_takeover_original_result(
    live: Option<&RuntimeBinding>,
    original: &RuntimeBinding,
    admitted: bool,
) -> bool {
    admitted == (live matches Some(binding)
        && exact_runtime_binding_fields(binding) == exact_runtime_binding_fields(original))
}

pub open spec fn image_takeover_source_result(
    live: Option<&RuntimeBinding>,
    suspended: Option<&RuntimeBinding>,
    original: &RuntimeBinding,
    source: ImageTakeoverSource,
) -> bool {
    let exact = exact_runtime_binding_fields(original);
    let live_source = live matches Some(binding)
        && exact_runtime_binding_fields(binding) == exact
        && (binding.boot_id matches Some(boot) && boot@.len() > 0);
    let recovery_source = live is None
        && (suspended matches Some(binding) && exact_runtime_binding_fields(binding) == exact);
    if live_source {
        source is Original
    } else if recovery_source {
        source is ReadRecovery
    } else {
        source is Refused
    }
}

pub open spec fn image_takeover_recovery_result<E>(
    observed: Option<Result<(), E>>,
    admitted: bool,
) -> bool {
    admitted == (observed is Some && observed->0 is Ok)
}

pub open spec fn image_takeover_receiver_result(
    source: bool,
    original: &RuntimeBinding,
    sandbox: &str,
    generation: Option<u64>,
    dispatch: &ImageTakeoverDispatch,
    home: ImageTakeoverHome,
    plan: ImageTakeoverReceiver,
) -> bool {
    let address = source && generation is Some && original.runtime_id@ == dispatch.handle@
        && sandbox@ == dispatch.sandbox@;
    let fresh = !(original.boot_id matches Some(boot) && boot@ == dispatch.boot@);
    let exact_home = home matches ImageTakeoverHome::Observed(Some(identity)) && identity@ == dispatch.home@;
    let eligible = address && exact_home && fresh && generation == Some(dispatch.generation);
    if address && home is Unread {
        plan is ReadHome
    } else if eligible {
        plan is Grant
    } else {
        plan is Refused
    }
}

pub open spec fn image_takeover_original_read_result<P>(
    observed: ImageTakeoverOriginalRead<P>,
    admitted: bool,
) -> bool {
    admitted == (
        observed matches ImageTakeoverOriginalRead::Anchor(None)
        || observed matches ImageTakeoverOriginalRead::Launch(Confirmed::Replayed(None))
    )
}

pub open spec fn image_takeover_anchor_result<D>(
    generation: u64,
    anchor: Option<(u64, D)>,
    deadline: Option<D>,
) -> bool {
    if let Some((recorded, held)) = anchor {
        &&& (generation == recorded ==> deadline == Some(held))
        &&& (generation != recorded ==> deadline is None)
    } else {
        deadline is None
    }
}

}
