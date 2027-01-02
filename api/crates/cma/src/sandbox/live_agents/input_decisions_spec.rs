verus! {

pub open spec fn live_input_resolution_rule<T, O>(
    observed: Option<(&T, InputStatus)>,
    owner: Option<&O>,
    result: LiveInputResolution<'_, T>,
) -> bool {
    let usable = observed matches Some((entry, status)) && status is Usable;
    let stale = observed matches Some((entry, status))
        && (status is WrongGeneration || status is WrongOwner || status is ExpiredOwner
            || (status is RecorderEnded && owner is Some));
    &&& (result is Connected) == usable
    &&& if let LiveInputResolution::Connected(actual) = result {
        observed matches Some((original, _)) && actual == original
    } else {
        !usable
    }
    &&& (result is StaleGeneration) == stale
    &&& (result is NotFound) == (!usable && !stale)
}

pub open spec fn live_owner_observation_rule<T>(
    status: InputStatus,
    manager: Option<&T>,
    step: LiveOwnerObservation<'_, T>,
) -> bool {
    if status is CheckOwner {
        match manager {
            Some(known) => step matches LiveOwnerObservation::Read(actual) && actual == known,
            None => step matches LiveOwnerObservation::LocalCurrent(current) && current,
        }
    } else {
        step matches LiveOwnerObservation::Keep(original) && original == status
    }
}

pub open spec fn live_input_observation_rule(
    observed: LiveInputObservation,
    result: (InputStatus, Option<u64>),
) -> bool {
    match observed {
        LiveInputObservation::Published { status, nonce } =>
            result.0 == status && result.1 == Some(nonce),
        LiveInputObservation::NoEntry { staged } =>
            result.1 is None && (result.0 is Unpublished) == staged
                && (result.0 is Missing) == !staged,
    }
}

pub open spec fn unresolved_live_input_rule(status: InputStatus, reason: Option<&str>) -> bool {
    let target = status is WrongGeneration || status is WrongConversation;
    let owner = status is WrongOwner || status is CheckOwner || status is ExpiredOwner
        || status is WrongFence || status is ClosedAtWrongFence || status is ClosedAtOlderFence;
    let missing = status is RecorderEnded || status is Missing;
    &&& (reason is None) == (status is Usable)
    &&& target ==> (reason matches Some(text) && text@ == "stale_target"@)
    &&& owner ==> (reason matches Some(text) && text@ == "stale_owner"@)
    &&& status is Unpublished ==> (reason matches Some(text) && text@ == "unpublished"@)
    &&& missing ==> (reason matches Some(text) && text@ == "missing_receiver"@)
    &&& status is SenderClosed ==> (reason matches Some(text) && text@ == "closed_sender"@)
}

pub open spec fn published_live_input_available_rule(status: Option<InputStatus>, available: bool) -> bool {
    available == (status matches Some(observed) && observed is Usable)
}

}
