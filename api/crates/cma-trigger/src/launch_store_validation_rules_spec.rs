use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn launch_store_identity_matches(a: LaunchAdmissionIdentity<'_>, b: LaunchAdmissionIdentity<'_>) -> bool {
    a.trigger@ == b.trigger@ && a.public@ == b.public@ && a.revision@ == b.revision@
}

pub open spec fn launch_admission_check_result(
    published: bool, launch: LaunchAdmissionIdentity<'_>, trigger: LaunchAdmissionIdentity<'_>,
    requires_review: bool, started: bool, confirmation_count: usize, head: u64, event: LaunchAdmissionFirstEvent,
    result: Result<(), LaunchAdmissionRefusal>,
) -> bool {
    let same_identity = launch_store_identity_matches(launch, trigger);
    let preconfirmed = requires_review && !started && confirmation_count > 0;
    let qualified = published && same_identity && !preconfirmed;
    &&& (result == Err(LaunchAdmissionRefusal::Retired)) == !published
    &&& (result == Err(LaunchAdmissionRefusal::Unavailable)) == (published && !same_identity)
    &&& (result == Err(LaunchAdmissionRefusal::Corrupt("publisher-required review cannot be preconfirmed")))
        == (published && same_identity && preconfirmed)
    &&& (result == Err(LaunchAdmissionRefusal::Corrupt("new Launch has a nonzero event head")))
        == (qualified && head != 0)
    &&& (result == Err(LaunchAdmissionRefusal::Corrupt("Launch admission omitted its Created event")))
        == (qualified && head == 0 && !(event is Created))
    &&& (result == Ok(())) == (qualified && head == 0 && event is Created)
}

pub open spec fn ready_observation_check_result<T>(
    ready: bool, finishing: bool, revision: u64, expected: u64, events: usize, lease: Option<T>, result: Option<T>,
) -> bool {
    &&& (!ready || !finishing || revision != expected || events > 0) ==> result is None
    &&& (ready && finishing && revision == expected && events == 0) ==> result == lease
}

pub open spec fn next_launch_event_result(head: u64, number: Option<u64>) -> bool {
    &&& (number is None) == (head == u64::MAX)
    &&& number is Some ==> (number->0 as int) == (head as int) + 1
}

pub open spec fn same_handoff_identity_result(current: HandoffIdentity<'_>, changed: HandoffIdentity<'_>, result: bool) -> bool {
    result == (current.id@ == changed.id@ && current.owner@ == changed.owner@
        && current.launch@ == changed.launch@ && current.service@ == changed.service@
        && current.intent@ == changed.intent@ && current.provider_id@ == changed.provider_id@)
}

pub open spec fn optional_launch_text_result(a: Option<&str>, b: Option<&str>, result: bool) -> bool {
    result == ((a is None && b is None) || (a is Some && b is Some && a->0@ == b->0@))
}

pub open spec fn same_immutable_launch_fields_result(
    current: ImmutableLaunchFields<'_>, changed: ImmutableLaunchFields<'_>, result: bool,
) -> bool {
    result == (current.id@ == changed.id@ && launch_store_identity_matches(current.identity, changed.identity)
        && current.owner@ == changed.owner@ && current.creator_authority == changed.creator_authority
        && optional_launch_text_result(current.placement, changed.placement, true)
        && optional_launch_text_result(current.referrer, changed.referrer, true)
        && optional_launch_text_result(current.input_binding, changed.input_binding, true)
        && current.key@ == changed.key@ && current.fingerprint@ == changed.fingerprint@
        && current.created_at@ == changed.created_at@ && current.event_head == changed.event_head)
}
}
