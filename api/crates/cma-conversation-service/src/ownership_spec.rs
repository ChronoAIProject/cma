verus! {

pub open spec fn borrow_owner_stamp_rule(
    agent: &String, instance: &String, epoch: u64, protocol: u32, result: OwnerStamp<'_>,
) -> bool {
    (result.0@, result.1@, result.2, result.3) == (agent@, instance@, epoch, protocol)
}

pub open spec fn exact_owner_rule(expected: OwnerStamp, observed: Option<OwnerStamp>, result: bool) -> bool {
    result <==> observed is Some
        && observed->Some_0.0@ == expected.0@ && observed->Some_0.1@ == expected.1@
        && observed->Some_0.2 == expected.2 && observed->Some_0.3 == expected.3
}

pub open spec fn local_owner_rule(agent: &str, instance: &str, captured: OwnerStamp, result: bool) -> bool {
    result <==> agent@ == captured.0@ && instance@ == captured.1@
}

pub open spec fn recording_owner_rule(expected: OwnerStamp, captured: Option<OwnerStamp>, current: bool, result: bool) -> bool {
    result <==> exact_owner_rule(expected, captured, true) && current
}

pub open spec fn attachment_owner_plan_rule(agent: &str, instance: Option<&str>, captured: Option<OwnerStamp>, current: bool, ready: bool, result: AttachmentOwner) -> bool {
    let ready_owner = captured is Some && captured->Some_0.0@ == agent@
        && captured->Some_0.1@ == instance->Some_0@ && current && ready;
    match result {
        AttachmentOwner::Local => instance is None,
        AttachmentOwner::Owned => instance is Some && ready_owner,
        AttachmentOwner::Refuse => instance is Some && !ready_owner,
    }
}

pub open spec fn recording_target_rule(conversation: &str, generation: u64, entry: Option<(&str, u64, bool, bool)>, result: bool) -> bool {
    result <==> entry is Some && entry->Some_0.0@ == conversation@
        && entry->Some_0.1 == generation && entry->Some_0.2 && !entry->Some_0.3
}
}
