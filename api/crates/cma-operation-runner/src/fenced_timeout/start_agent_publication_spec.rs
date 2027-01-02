verus! {

pub open spec fn registry_publication_result(
    published: Option<(bool, bool)>, staged: Option<bool>, action: RegistryPublication,
) -> bool {
    let live = published matches Some((running, open)) && running && open;
    let ready = staged matches Some(exact) && exact;
    let different = staged matches Some(exact) && !exact;
    &&& (action is AlreadyPublished <==> live)
    &&& (action is ReadStaged <==> published is None && staged is None)
    &&& (action is RemoveStaged <==> published is None && ready)
    &&& (action is NotAttached <==> (published is Some && !live) || (published is None && different))
}

pub open spec fn registry_activation_result(
    sender_open: bool, recorder_running: Option<bool>, activation: Option<Option<Option<bool>>>,
    action: RegistryActivation,
) -> bool {
    let running = recorder_running matches Some(running) && running;
    let stopped = recorder_running matches Some(running) && !running;
    let no_channel = activation matches Some(None);
    let waiting = activation matches Some(Some(None));
    let applied = activation matches Some(Some(Some(applied))) && applied;
    let rejected = activation matches Some(Some(Some(applied))) && !applied;
    &&& (action is ReadTask <==> sender_open && recorder_running is None)
    &&& (action is TakeActivation <==> sender_open && running && activation is None)
    &&& (action is SendActivation <==> sender_open && running && waiting)
    &&& (action is Install <==> sender_open && running && (no_channel || applied))
    &&& (action is Abort <==> !sender_open || stopped || (running && rejected))
}

pub open spec fn registry_published_read_result(
    expected: (&str, u64), observed: Option<(&str, u64, bool, bool)>,
    current: Option<bool>, action: RegistryPublishedRead,
) -> bool {
    let exact = observed matches Some((conversation, generation, published, _))
        && (conversation@, generation) == (expected.0@, expected.1) && published;
    let owned = observed matches Some((_, _, _, owned)) && owned;
    let live = current matches Some(current) && current;
    let expired = current matches Some(current) && !current;
    &&& (action is ReadOwner <==> exact && owned && current is None)
    &&& (action is Accept <==> exact && (!owned || live))
    &&& (action is Refuse <==> !exact || (owned && expired))
}

pub open spec fn registry_verified_placement_result(
    expected: (&str, &str), placement: Option<(&str, &str)>, requested: (&str, u64, u64),
    lost: Option<(Option<&str>, u64, u64, bool)>, route: RegistryVerifiedPlacement,
) -> bool {
    let placed = placement matches Some((agent, sandbox)) && (agent@, sandbox@) == (expected.0@, expected.1@);
    let recovering = lost matches Some((Some(conversation), generation, fence, fenced))
        && fenced && (conversation@, generation, fence) == (requested.0@, requested.1, requested.2);
    &&& (route is Refuse <==> !placed)
    &&& (route is Recover <==> placed && recovering)
    &&& (route is CheckWatermark <==> placed && !recovering)
}

}
