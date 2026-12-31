verus! {

pub open spec fn pause_replay_permit_rule<T, I>(
    replay: &ProviderReplay<T, I>, permit: Option<&T>,
) -> bool {
    &&& (permit is Some <==> replay is Pause)
    &&& (replay matches ProviderReplay::Pause(expected) ==> permit == Some(expected))
}

pub open spec fn revive_replay_permit_rule<T, I>(
    replay: &ProviderReplay<T, I>, permit: Option<&T>,
) -> bool {
    &&& (permit is Some <==> replay is Revive)
    &&& (replay matches ProviderReplay::Revive(expected) ==> permit == Some(expected))
}

pub open spec fn image_replay_permit_rule<T, I>(
    replay: &ProviderReplay<T, I>, effect: ImageUpdateEffect, permit: Option<&I>,
) -> bool {
    &&& (permit is Some <==> (replay matches ProviderReplay::ImageUpdate(observed, _) && *observed == effect))
    &&& match replay {
        ProviderReplay::ImageUpdate(observed, expected) if *observed == effect =>
            permit == Some(expected),
        _ => true,
    }
}
}
