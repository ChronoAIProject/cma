verus! {

pub open spec fn diagnostic_hex_byte(byte: u8) -> bool {
    b'0' <= byte <= b'9' || b'A' <= byte <= b'F' || b'a' <= byte <= b'f'
}

pub open spec fn http_event_stream_token() -> Seq<u8> {
    seq![b't', b'e', b'x', b't', b'/', b'e', b'v', b'e', b'n', b't', b'-',
        b's', b't', b'r', b'e', b'a', b'm']
}

pub open spec fn http_event_stream_bounds(header: Seq<u8>, start: int, end: int) -> bool {
    let token = http_event_stream_token();
    let token_end = start + token.len();
    &&& 0 <= start <= token_end <= end <= header.len()
    &&& crate::all_ows(header.take(start))
    &&& header.subrange(start, token_end as int) == token
    &&& crate::all_ows(header.subrange(token_end as int, end))
    &&& (end == header.len() || header[end] == b';')
}

pub open spec fn http_event_stream_media_type(header: Seq<u8>) -> bool {
    exists|start: int, end: int| #[trigger] http_event_stream_bounds(header, start, end)
}

pub open spec fn http_observation_method_rule(method: &str, label: &str) -> bool {
    let methods = set!["GET"@, "POST"@, "PUT"@, "PATCH"@, "DELETE"@, "HEAD"@, "OPTIONS"@];
    &&& (methods.contains(method@) ==> label@ == method@)
    &&& (!methods.contains(method@) ==> label@ == "OTHER"@)
}

pub open spec fn retained_context_route_rule(method: &str, route: &str, allowed: bool) -> bool {
    allowed <==> method@ == "GET"@
        && route@ == "/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}/events/{event_id}"@
}

pub open spec fn diagnostic_correlation_rule(
    first: Option<&[u8]>, second: Option<&[u8]>, selected: Option<&[u8]>,
) -> bool {
    let unique = first.is_some() && second.is_none();
    let valid = first.is_some() && crate::lower_hex_rule(first.unwrap()@, 32, true);
    &&& (selected.is_some() <==> unique && valid)
    &&& (selected.is_some() ==> selected == first)
}

pub open spec fn diagnostic_attempt_rule(
    first: Option<&[u8]>,
    second: Option<&[u8]>,
    plan: (Option<&[u8]>, &str),
) -> bool {
    &&& diagnostic_correlation_rule(first, second, plan.0)
    &&& ((plan.1@ == "propagated"@) <==> plan.0.is_some())
    &&& ((plan.1@ == "absent"@) <==> first.is_none())
    &&& ((plan.1@ == "invalid"@) <==> (first.is_some() && plan.0.is_none()))
}

pub open spec fn context_phase_outcomes_rule<T>(
    entered: Option<&T>,
    now: &T,
    status: Option<u16>,
    plan: (&str, &str, &T),
) -> bool {
    &&& (entered.is_some() ==> plan.2 == entered.unwrap())
    &&& (entered.is_none() ==> plan.2 == now)
    &&& ((plan.0@ == "completed"@) <==> entered.is_some())
    &&& ((plan.0@ == "refused"@) <==> (entered.is_none() && status.is_some()))
    &&& ((plan.0@ == "cancelled"@) <==> (entered.is_none() && status.is_none()))
    &&& ((plan.1@ == "completed"@) <==> status.is_some())
    &&& ((plan.1@ == "cancelled"@) <==> status.is_none())
}

pub open spec fn diagnostic_request_hash_rule(hash: &str, label: &str) -> bool {
    let bytes = vstd::utf8::encode_utf8(hash@);
    let valid = bytes.len() == 64
        && (forall|i: int| 0 <= i < bytes.len() ==> diagnostic_hex_byte(#[trigger] bytes[i]));
    &&& (valid ==> label == hash)
    &&& (!valid ==> label@ == "none"@)
}

pub open spec fn context_diagnostics_enabled_rule(
    policy: Option<Option<bool>>, local: Option<bool>, enabled: bool,
) -> bool {
    enabled <==> policy == Some(Some(true)) || (policy.is_none() && local == Some(true))
}

pub open spec fn http_event_stream_content_type_rule(header: Seq<u8>, observed: bool) -> bool {
    observed == http_event_stream_media_type(header)
}

pub open spec fn http_event_stream_observation_rule(
    header: Option<&[u8]>, status: u16, plan: (bool, bool),
) -> bool {
    &&& (plan.0 <==> header.is_some() && http_event_stream_media_type(header.unwrap()@))
    &&& (plan.1 <==> plan.0 && 200 <= status <= 299)
}

pub open spec fn http_body_finish_plan_rule(
    finished: bool,
    end: BodyEnd,
    contract_observed: bool,
    sse: bool,
    plan: Option<(&str, [Option<HttpBodyEffect>; 4])>,
) -> bool {
    &&& (plan.is_some() <==> !finished)
    &&& (plan.is_some() ==> {
        let (label, events) = plan.unwrap();
        &&& (end is Eof ==> label@ == "eof"@)
        &&& (end is Error ==> label@ == "error"@)
        &&& (end is Dropped ==> label@ == "dropped"@)
        &&& (contract_observed ==> events@[0] == Some(HttpBodyEffect::ContractClosed))
        &&& (!contract_observed ==> events@[0].is_none())
        &&& events@[1] == Some(HttpBodyEffect::BodyClosed)
        &&& events@[2] == Some(HttpBodyEffect::BodyLifetime)
        &&& (sse ==> events@[3] == Some(HttpBodyEffect::SseClosed))
        &&& (!sse ==> events@[3].is_none())
    })
}

pub open spec fn http_body_poll_rule(
    observed: HttpBodyPoll,
    plan: (Option<usize>, HttpBodyPollAction),
) -> bool {
    &&& (if let HttpBodyPoll::Frame { bytes } = observed {
        plan.0 == bytes
    } else {
        plan.0.is_none()
    })
    &&& (plan.1 is Wait <==> observed is Pending)
    &&& (plan.1 is CheckEnd <==> observed is Frame)
    &&& (plan.1 is FinishError <==> observed is Error)
    &&& (plan.1 is FinishEof <==> observed is Exhausted)
}

pub open spec fn http_body_end_signal_rule(ended: bool, result: Option<BodyEnd>) -> bool {
    &&& (result.is_some() <==> ended)
    &&& (result.is_some() ==> result.unwrap() is Eof)
}

pub open spec fn http_attempt_finish_rule(
    responded: bool, effects: [Option<HttpAttemptEffect>; 4],
) -> bool {
    &&& effects@[0] == Some(HttpAttemptEffect::Classify)
    &&& effects@[1] == Some(HttpAttemptEffect::ReleaseInFlight)
    &&& (effects@[2] == Some(HttpAttemptEffect::CountCancellation) <==> !responded)
    &&& (effects@[3] == Some(HttpAttemptEffect::ObserveCancellationTime) <==> !responded)
    &&& (responded ==> effects@[2].is_none() && effects@[3].is_none())
}

}
