use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn bounded_limit_rule(limit: usize, result: bool) -> bool {
    result <==> limit != 0
}

pub open spec fn charge_stream_rule(method: &str, template: Option<&str>, result: bool) -> bool {
    result <==> template is Some && {
        let selected = template->Some_0;
        let reads = selected@ == "/api/v1/agui/events"@ || selected@ == "/api/v1/agui/launches/{id}/events"@ || selected@ == "/api/v2/agents/{agent_id}/events"@ || selected@ == "/api/v2/responses/{response_id}/events"@;
        let writes = selected@ == "/api/v1/agui/run"@ || selected@ == "/api/v1/responses"@ || selected@ == "/api/v2/responses"@ || selected@ == "/api/v2/agents/{agent_id}/responses"@;
        ((method@ == "GET"@ || method@ == "HEAD"@) && reads) || (method@ == "POST"@ && writes)
    }
}

pub open spec fn continue_frames_rule<T>(success: bool, state: T, result: Option<T>) -> bool {
    result == if success { Some(state) } else { None }
}
pub open spec fn retained_frame_rule<F, E, S>(
    frame: Option<Result<F, E>>,
    state: S,
    result: Option<(Result<F, E>, Option<S>)>,
) -> bool {
    match result {
        None => frame is None,
        Some((item, next)) => frame == Some(item)
            && (item is Ok ==> next == Some(state))
            && (item is Err ==> next is None),
    }
}

}
