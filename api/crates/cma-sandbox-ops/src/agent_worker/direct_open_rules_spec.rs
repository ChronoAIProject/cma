verus! {

pub open spec fn direct_open_hydration_rule(
    unavailable_message: Option<&[u8]>, result: bool,
) -> bool {
    result <==> (unavailable_message.is_some()
        && crate::rules::prefix_matches(unavailable_message.unwrap()@, b"unknown runtime "@))
}

pub open spec fn direct_open_retry_rule(
    cache_miss: bool,
    bound: bool,
    hydration: Option<Result<(), ()>>,
    result: DirectOpenRetry,
) -> bool {
    &&& (result is Hydrate) <==> (cache_miss && bound && hydration.is_none())
    &&& (result is Replay) <==> (cache_miss && bound && hydration == Some(Ok(())))
    &&& (result is KeepFirst) <==> (!cache_miss || !bound || hydration == Some(Err(())))
}

pub open spec fn direct_open_handoff_rule(
    successor: bool,
    reply: Result<(), ()>,
    current: Option<bool>,
    result: DirectOpenHandoff,
) -> bool {
    let accepted_successor = successor && reply is Ok;
    &&& (result is Return) <==> !accepted_successor
    &&& (result is ReadScope) <==> (accepted_successor && current.is_none())
    &&& (result is Confirm) <==> (accepted_successor && current == Some(true))
    &&& (result is Superseded) <==> (accepted_successor && current == Some(false))
}

}
