verus! {

pub open spec fn sign_in_parent_rule(request: bool, before: AgentStatus, after: AgentStatus, result: bool) -> bool {
    result == (request || (before is Starting && after is Ready))
}

pub open spec fn sign_in_write_rule<S>(changed: Option<S>, stored: S, request: bool, result: Option<S>) -> bool {
    match changed {
        Some(next) => result == Some(next),
        None => result == (if request { Some(stored) } else { None }),
    }
}

pub open spec fn sign_in_event_rule(event: Option<SignInEvent>, requested: bool) -> bool {
    requested <==> (event matches Some(SignInEvent::Required))
}

}
