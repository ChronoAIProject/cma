verus! {

pub open spec fn key_step_rule(
    enabled: bool, status: Option<u16>, renewed: bool, result: KeyStep,
) -> bool {
    let rejected = enabled && status == Some(401u16);
    &&& result is Renew <==> rejected && !renewed
    &&& result is Wait <==> (enabled && status is None) || (rejected && renewed)
    &&& result is Existing <==> !enabled || (status is Some && !rejected)
}

pub open spec fn press_step_rule(
    person: bool, session: bool, enabled: bool, working: bool, renewable: bool, attempted: bool, result: PressStep,
) -> bool {
    let allowed = person && session && enabled;
    let recheck = renewable && !attempted;
    &&& result is Refuse <==> !person || !session
    &&& result is Unavailable <==> person && session && !enabled
    &&& result is Renew <==> allowed && recheck
    &&& result is Fetch <==> allowed && !recheck && !working
    &&& result is Wake <==> allowed && !recheck && working
}

pub open spec fn access_end_rule(
    waiting: bool, missing: bool, deadline: bool, result: AccessEnd,
) -> bool {
    &&& result is MissingService <==> missing
    &&& result is TimedOut <==> waiting && !missing && deadline
    &&& result is Ordinary <==> !missing && (!waiting || !deadline)
}

pub open spec fn recheck_handle_rule(
    same_owner: bool, same_incarnation: bool, same_handle: bool, before: u64, after: u64, result: bool,
) -> bool {
    let retained = same_owner && same_incarnation && same_handle;
    result <==> retained && after as int == before as int + 1
}

pub open spec fn binding_offer_rule(
    status: Option<u16>, code: Option<&str>, result: BindingOffer,
) -> bool {
    let offered = status == Some(400u16) && code.is_some() && code.unwrap()@ =~= "invalid_request"@;
    let server = status.is_some() && 500 <= status.unwrap() <= 599;
    let fault = status.is_none() || status == Some(429u16) || server;
    &&& result is Offered <==> offered
    &&& result is Fault <==> fault
    &&& result is Off <==> !offered && !fault
}

}
