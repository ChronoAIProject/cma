use maintenance_producer::input_rule::{
    live_input_observation, live_owner_observation, published_live_input_available,
    resolve_live_input, unresolved_live_input, InputStatus, LiveInputObservation,
    LiveInputResolution, LiveOwnerObservation,
};
use vstd::prelude::*;

verus! {

fn check_live_input_resolution(entry: &u64, owner: Option<&u8>, status: InputStatus) {
    let ghost prior = status;
    let answer = resolve_live_input(Some((entry, status)), owner);
    let ended = resolve_live_input(Some((entry, InputStatus::RecorderEnded)), Some(&1_u8));
    let unowned = resolve_live_input(Some((entry, InputStatus::RecorderEnded)), None::<&u8>);
    let missing = resolve_live_input::<u64, u8>(None, Some(&1_u8));
    let ghost original = match prior {
        InputStatus::Usable => answer matches LiveInputResolution::Connected(original) && original == entry,
        InputStatus::WrongGeneration | InputStatus::WrongOwner | InputStatus::ExpiredOwner => answer is StaleGeneration,
        InputStatus::RecorderEnded => (answer is StaleGeneration) == (owner is Some)
            && (answer is NotFound) == (owner is None),
        _ => answer is NotFound,
    };
    assert(original && ended is StaleGeneration && unowned is NotFound && missing is NotFound); // checks live_input_resolution_rule with check_live_input_resolution in sandbox::live_agents::capacity::tests::closed_input_is_not_usable_while_the_recorder_lives
}

fn check_live_owner_observation(status: InputStatus, manager: Option<&u64>) {
    let ghost prior = status;
    let next = live_owner_observation(status, manager);
    let ghost next = next;
    let unmanaged = live_owner_observation::<u64>(InputStatus::CheckOwner, None);
    let current = live_owner_observation(InputStatus::CheckOwner, Some(&37_u64));
    let ghost exact = match (prior, manager) {
        (InputStatus::CheckOwner, Some(owner)) => next matches LiveOwnerObservation::Read(original) && original == owner,
        (InputStatus::CheckOwner, None) => next matches LiveOwnerObservation::LocalCurrent(current) && current,
        _ => next matches LiveOwnerObservation::Keep(status) && status == prior,
    };
    let ghost read_original = current matches LiveOwnerObservation::Read(original) && *original == 37;
    let ghost locally_current = unmanaged matches LiveOwnerObservation::LocalCurrent(current) && current;
    assert(exact && locally_current && read_original); // checks live_owner_observation_rule with check_live_owner_observation in sandbox::live_agents::capacity::tests::observing_registry_input_keeps_original_status_and_nonce
}

fn check_live_input_observation(status: InputStatus, nonce: u64) {
    let ghost original = status;
    let observed = live_input_observation(LiveInputObservation::Published { status, nonce });
    let absent = live_input_observation(LiveInputObservation::NoEntry { staged: false });
    let pending = live_input_observation(LiveInputObservation::NoEntry { staged: true });
    let ghost missing = absent.0 is Missing && absent.1 is None;
    let ghost staged = pending.0 is Unpublished && pending.1 is None;
    assert(observed.0 == original && observed.1 == Some(nonce) && missing && staged); // checks live_input_observation_rule with check_live_input_observation in sandbox::live_agents::capacity::tests::observing_registry_input_keeps_original_status_and_nonce
}

fn check_unresolved_live_input(status: InputStatus) {
    let ghost prior = status;
    let observed = unresolved_live_input(status);
    let ghost matches_input = match prior {
        InputStatus::Usable => observed is None,
        InputStatus::WrongGeneration | InputStatus::WrongConversation => observed matches Some(text) && text@ == "stale_target"@,
        InputStatus::WrongOwner | InputStatus::CheckOwner | InputStatus::ExpiredOwner
            | InputStatus::WrongFence | InputStatus::ClosedAtWrongFence | InputStatus::ClosedAtOlderFence => observed matches Some(text) && text@ == "stale_owner"@,
        InputStatus::Unpublished => observed matches Some(text) && text@ == "unpublished"@,
        InputStatus::RecorderEnded | InputStatus::Missing => observed matches Some(text) && text@ == "missing_receiver"@,
        InputStatus::SenderClosed => observed matches Some(text) && text@ == "closed_sender"@,
    };
    assert(matches_input); // checks unresolved_live_input_rule with check_unresolved_live_input in sandbox::live_agents::recovery::missing::missing_tests::unresolved_reason_preserves_staging_and_exact_target
}

fn check_published_live_input_available(status: Option<InputStatus>) {
    let ghost prior = status;
    let observed = published_live_input_available(status);
    let usable = published_live_input_available(Some(InputStatus::Usable));
    let closed = published_live_input_available(Some(InputStatus::SenderClosed));
    let absent = published_live_input_available(None);
    assert(observed == (prior matches Some(received) && received is Usable) && usable && !closed && !absent); // checks published_live_input_available_rule with check_published_live_input_available in sandbox::live_agents::capacity::tests::published_attachment_binds_the_exact_conversation_and_generation
}

}
