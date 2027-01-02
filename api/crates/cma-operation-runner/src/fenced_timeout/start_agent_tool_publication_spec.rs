verus! {

#[verifier::prophetic]
pub open spec fn numbered_options_comparable<'a, Options, Eq: FnOnce(&'a Options, &'a Options) -> bool>(
    requested: &'a Options, options: Option<&'a Options>, equal: Eq,
) -> bool {
    options matches Some(options) ==> equal.requires((requested, options))
        && (exists |same: bool| #[trigger] equal.ensures((requested, options), same)
            && !equal.ensures((requested, options), !same))
}

#[verifier::prophetic]
pub open spec fn numbered_tool_read_result<'a, 'opts, Options, Eq: FnOnce(&'opts Options, &'opts Options) -> bool>(
    status: Option<AgentStatus>, requested_options: &'opts Options, options: Option<&'opts Options>,
    equal: Eq, digest: Option<bool>, requested: Option<&'a str>, confirmed: Option<&'a str>,
    setup: bool, next: NumberedToolRead<'a>,
) -> bool {
    let same = options matches Some(options) && (exists |answer: bool|
        #[trigger] equal.ensures((requested_options, options), answer) && answer);
    let different = options matches Some(options) && (exists |answer: bool|
        #[trigger] equal.ensures((requested_options, options), answer) && !answer);
    let digest_matches = digest matches Some(valid) && valid;
    let digest_changed = digest matches Some(valid) && !valid;
    let allowed = status is Some && same && digest_matches;
    let use_confirmed = !(status matches Some(AgentStatus::Starting)) && requested is None;
    let conversation = if use_confirmed { confirmed } else { requested };
    &&& (next is ReadOptions <==> status is Some && options is None)
    &&& (next is ReadDigest <==> status is Some && same && digest is None)
    &&& (next is Setup <==> allowed && setup)
    &&& (next is Publication <==> allowed && !setup)
    &&& (next matches NumberedToolRead::Setup(value) ==> value == conversation)
    &&& (next matches NumberedToolRead::Publication(value) ==> value == conversation)
    &&& (next is Refuse <==> status is None || different || (same && digest_changed))
}

pub open spec fn tool_agent_conversation_result(
    observed: Option<Option<&str>>, requested: Option<&str>, published: bool, allowed: bool,
) -> bool {
    let absent_allowed = observed matches Some(None) && !published;
    let same = observed matches Some(Some(live)) && requested matches Some(wanted)
        && live@ == wanted@;
    allowed <==> observed is Some && (requested is None || absent_allowed || same)
}

}
