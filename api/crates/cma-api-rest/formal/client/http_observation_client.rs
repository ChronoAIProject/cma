use vstd::prelude::*;

verus! {

pub fn check_http_observation_method(method: &str) {
    use cma_api_rest::http_observation_method;
    let label = http_observation_method(method);
    assert(method@ == "GET"@ || method@ == "POST"@ || method@ == "PUT"@ || method@ == "PATCH"@ || method@ == "DELETE"@ || method@ == "HEAD"@ || method@ == "OPTIONS"@ ==> label@ == method@); // checks http_observation_method_rule with http_observation_client::check_http_observation_method in relocated_http_rules_preserve_boundary_values
    let exact = http_observation_method("HEAD");
    let unclassified = http_observation_method("CONNECT");
    assert(exact@ == "HEAD"@ && unclassified@ == "OTHER"@);
}

pub fn check_retained_context_route(method: &str, route: &str) {
    use cma_api_rest::retained_context_route;
    let allowed = retained_context_route(method, route);
    assert(allowed ==> method@ == "GET"@); // checks retained_context_route_rule with http_observation_client::check_retained_context_route in relocated_http_rules_preserve_boundary_values
    let route = "/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}/events/{event_id}";
    let exact = retained_context_route("GET", route);
    let wrong_method = retained_context_route("POST", route);
    assert(exact && !wrong_method);
}

pub fn check_diagnostic_correlation(first: Option<&[u8]>, second: Option<&[u8]>) {
    use cma_api_rest::diagnostic_correlation;
    let selected = diagnostic_correlation(first, second);
    assert(selected.is_some() ==> second.is_none() && selected == first); // checks diagnostic_correlation_rule with http_observation_client::check_diagnostic_correlation in relocated_http_rules_preserve_boundary_values
    if let Some(bytes) = selected {
        assert(bytes@.len() == 32);
        assert(forall|i: int| 0 <= i < bytes@.len() ==>
            b'0' <= #[trigger] bytes@[i] <= b'9' || b'a' <= bytes@[i] <= b'f');
    }
    let input: &[u8] = &[b'a'; 32];
    let exact = diagnostic_correlation(Some(input), None);
    let absent_value = diagnostic_correlation(None, None);
    proof {
        assert(input@ =~= Seq::new(32, |_i: int| b'a'));
        assert(forall|i: int| 0 <= i < 32 ==> #[trigger] input@[i] == b'a');
    }
    assert(exact == Some(input) && absent_value.is_none());
}

pub fn check_diagnostic_attempt(first: Option<&[u8]>, second: Option<&[u8]>) {
    use cma_api_rest::diagnostic_attempt;
    let plan = diagnostic_attempt(first, second);
    assert(first.is_some() && second.is_some() ==> plan.0.is_none() && plan.1@ == "invalid"@); // checks diagnostic_attempt_rule with http_observation_client::check_diagnostic_attempt in retained_context_observation_preserves_phase_and_correlation
    assert(first.is_none() ==> plan.0.is_none() && plan.1@ == "absent"@);
    assert(plan.0.is_some() ==> plan.0 == first && plan.1@ == "propagated"@);
    let bytes: &[u8] = &[b'a'; 32];
    let propagated = diagnostic_attempt(Some(bytes), None);
    let duplicate = diagnostic_attempt(Some(bytes), Some(bytes));
    proof {
        assert(bytes@ =~= Seq::new(32, |_i: int| b'a'));
        assert(forall|i: int| 0 <= i < 32 ==> #[trigger] bytes@[i] == b'a');
    }
    assert(propagated.0 == Some(bytes) && propagated.1@ == "propagated"@);
    assert(duplicate.0.is_none() && duplicate.1@ == "invalid"@);
}

pub fn check_context_phase_outcomes(entered: Option<&u64>, now: &u64, status: Option<u16>) {
    use cma_api_rest::context_phase_outcomes;
    let plan = context_phase_outcomes(entered, now, status);
    assert(plan.1@ == "completed"@ || plan.1@ == "cancelled"@); // checks context_phase_outcomes_rule with http_observation_client::check_context_phase_outcomes in retained_context_observation_preserves_phase_and_correlation
    assert(entered.is_some() ==> plan.0@ == "completed"@ && plan.2 == entered.unwrap());
    assert(entered.is_none() ==> plan.2 == now);
    assert(plan.1@ == "completed"@ <==> status.is_some());

    let completed = context_phase_outcomes(Some(&10u64), &25u64, None);
    assert(completed.0@ == "completed"@ && completed.1@ == "cancelled"@ && *completed.2 == 10);
    let refused = context_phase_outcomes(None, &25u64, Some(403u16));
    assert(refused.0@ == "refused"@ && refused.1@ == "completed"@ && *refused.2 == 25);
}

pub fn check_diagnostic_request_hash(hash: &str) {
    use cma_api_rest::diagnostic_request_hash;
    let label = diagnostic_request_hash(hash);
    let ghost bytes = vstd::utf8::encode_utf8(hash@);
    assert(bytes.len() != 64 ==> label@ == "none"@); // checks diagnostic_request_hash_rule with http_observation_client::check_diagnostic_request_hash in request_hash_label_requires_exact_ascii_hex
    assert(label@ != "none"@ ==> label == hash && bytes.len() == 64);
    assert(label@ != "none"@ ==> forall|i: int| 0 <= i < bytes.len() ==>
        b'0' <= #[trigger] bytes[i] <= b'9' || b'A' <= bytes[i] <= b'F' || b'a' <= bytes[i] <= b'f');
    let blank = diagnostic_request_hash("");
    proof {
        reveal_strlit("");
        reveal_with_fuel(vstd::utf8::encode_utf8, 2);
        assert(""@ =~= Seq::<char>::empty());
    }
    assert(blank@ == "none"@);
}

pub fn check_context_diagnostics_enabled(policy: Option<Option<bool>>, local: Option<bool>) {
    use cma_api_rest::context_diagnostics_enabled;
    let enabled = context_diagnostics_enabled(policy, local);
    assert(policy == Some(None) ==> !enabled); // checks context_diagnostics_enabled_rule with http_observation_client::check_context_diagnostics_enabled in retained_context_observation_preserves_phase_and_correlation
    assert(policy == Some(Some(true)) ==> enabled);
    assert(policy == Some(Some(false)) ==> !enabled);
    assert(policy.is_none() ==> enabled == (local == Some(true)));

    let absent = context_diagnostics_enabled(None, Some(true));
    let explicitly_disabled = context_diagnostics_enabled(Some(Some(false)), Some(true));
    assert(absent && !explicitly_disabled);
}

pub fn check_http_event_stream_observation(header: Option<&[u8]>, status: u16) {
    use cma_api_rest::http_event_stream_observation;
    let plan = http_event_stream_observation(header, status);
    assert(plan.1 ==> 200 <= status <= 299 && plan.0); // checks http_event_stream_observation_rule with http_observation_client::check_http_event_stream_observation in http_event_stream_observation_preserves_media_type_and_success
    assert(header.is_none() ==> plan == (false, false));
}

pub fn check_http_body_finish_plan(finished: bool, end: cma_api_rest::BodyEnd, contract: bool, sse: bool) {
    use cma_api_rest::{http_body_finish_plan, BodyEnd, HttpBodyEffect};
    let planned = http_body_finish_plan(finished, end, contract, sse);
    if let Some((label, events)) = planned {
        assert(events@[1] == Some(HttpBodyEffect::BodyClosed) && events@[2] == Some(HttpBodyEffect::BodyLifetime)); // checks http_body_finish_plan_rule with http_observation_client::check_http_body_finish_plan in http_body_finish_emits_exact_order_once
        assert(end is Dropped ==> label@ == "dropped"@);
        assert(events@[0].is_some() <==> contract);
        assert(events@[3].is_some() <==> sse);
    }
    assert(planned.is_some() <==> !finished);

    let terminal = http_body_finish_plan(false, BodyEnd::Error, true, false);
    let again = http_body_finish_plan(true, BodyEnd::Error, true, false);
    assert(again.is_none());
    assert(terminal.is_some());
    let ghost (label, events) = terminal.unwrap();
    assert(label@ == "error"@ && events@[0] == Some(HttpBodyEffect::ContractClosed) && events@[3].is_none());
}

pub fn check_http_body_poll(bytes: Option<usize>) {
    use cma_api_rest::{http_body_poll, HttpBodyPoll, HttpBodyPollAction};
    let frame = http_body_poll(HttpBodyPoll::Frame { bytes });
    assert(frame == (bytes, HttpBodyPollAction::CheckEnd)); // checks http_body_poll_rule with http_observation_client::check_http_body_poll in http_body_poll_keeps_byte_count_and_terminal_class
    let pending = http_body_poll(HttpBodyPoll::Pending);
    assert(pending == (None, HttpBodyPollAction::Wait));
    let error = http_body_poll(HttpBodyPoll::Error);
    assert(error == (None, HttpBodyPollAction::FinishError));
    let eof = http_body_poll(HttpBodyPoll::Exhausted);
    assert(eof == (None, HttpBodyPollAction::FinishEof));
}

pub fn check_http_body_end_signal(ended: bool) {
    use cma_api_rest::http_body_end_signal;
    let result = http_body_end_signal(ended);
    assert(result.is_some() <==> ended); // checks http_body_end_signal_rule with http_observation_client::check_http_body_end_signal in http_body_end_signal_finishes_only_on_eof
    assert(result.is_some() ==> result.unwrap() is Eof);
}

pub fn check_http_attempt_finish(responded: bool) {
    use cma_api_rest::{http_attempt_finish, HttpAttemptEffect};
    let effects = http_attempt_finish(responded);
    assert(effects@[0] == Some(HttpAttemptEffect::Classify) && effects@[1] == Some(HttpAttemptEffect::ReleaseInFlight)); // checks http_attempt_finish_rule with http_observation_client::check_http_attempt_finish in http_attempt_cancellation_effects_follow_classification
    assert(responded ==> effects@[2].is_none() && effects@[3].is_none());
    assert(!responded ==> effects@[2] == Some(HttpAttemptEffect::CountCancellation));
    assert(!responded ==> effects@[3] == Some(HttpAttemptEffect::ObserveCancellationTime));
}

pub fn check_http_event_stream_empty_content_type() {
    let observed = cma_api_rest::http_event_stream_content_type(&[]);
    assert(!observed); // checks http_event_stream_content_type_rule with http_observation_client::check_http_event_stream_empty_content_type in http_event_stream_observation_preserves_media_type_and_success
}

pub fn check_http_event_stream_exact_content_type() {
    let exact: &[u8] = &[
        b't', b'e', b'x', b't', b'/', b'e', b'v', b'e', b'n', b't', b'-',
        b's', b't', b'r', b'e', b'a', b'm',
    ];
    let yes = cma_api_rest::http_event_stream_content_type(exact);
    proof {
        assert(exact@ =~= seq![b't', b'e', b'x', b't', b'/', b'e', b'v', b'e', b'n',
            b't', b'-', b's', b't', b'r', b'e', b'a', b'm']);
        assert(exact@.subrange(0, 17) =~= exact@);
        assert(exact@.take(0) =~= Seq::<u8>::empty());
        assert(exact@.subrange(17, 17) =~= Seq::<u8>::empty());
        assert(cma_api_rest::http_event_stream_bounds(exact@, 0, 17));
    }
    assert(yes);
}

pub fn check_http_event_stream_status_edges(header: Option<&[u8]>) {
    use cma_api_rest::http_event_stream_observation;
    let ok = http_event_stream_observation(header, 299);
    let refused = http_event_stream_observation(header, 300);
    assert(ok.0 == ok.1);
    assert(!refused.1);
}

}
