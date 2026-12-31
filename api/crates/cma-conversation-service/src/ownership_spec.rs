verus! {

pub open spec fn exact_owner_rule(expected: OwnerStamp, observed: Option<OwnerStamp>, result: bool) -> bool {
    result <==> observed is Some
        && observed->Some_0.0@ == expected.0@ && observed->Some_0.1@ == expected.1@
        && observed->Some_0.2 == expected.2 && observed->Some_0.3 == expected.3
}

pub open spec fn local_owner_rule(agent: &str, instance: &str, captured: OwnerStamp, result: bool) -> bool {
    result <==> agent@ == captured.0@ && instance@ == captured.1@
}

pub open spec fn recording_target_rule(conversation: &str, generation: u64, entry: Option<(&str, u64, bool, bool)>, result: bool) -> bool {
    result <==> entry is Some && entry->Some_0.0@ == conversation@
        && entry->Some_0.1 == generation && entry->Some_0.2 && !entry->Some_0.3
}
}
