use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn approval_route_rule(method: &str, path: &str, result: bool) -> bool {
    result <==> method@ == "POST"@ && path@ == "/api/v1/agui/run"@
}

pub open spec fn resume_items_rule(items: Option<usize>, result: bool) -> bool {
    result <==> items is Some && items->Some_0 != 0
}

pub open spec fn follow_key_rule(name: &str, result: bool) -> bool {
    result <==> name@ == "follow"@
}

pub open spec fn events_route_rule(method: &str, path: &str, result: bool) -> bool {
    result <==> method@ == "GET"@ && path@ == "/api/v1/agui/events"@
}

pub open spec fn bounded_replay_rule(first: Option<&str>, second: Option<&str>, result: bool) -> bool {
    result <==> first is Some && first->Some_0@ == "false"@ && second is None
}

pub open spec fn inspect_reply_rule(status: u16, result: bool) -> bool {
    result <==> status == 429
}

pub open spec fn observer_refusal_rule(code: Option<&str>, result: bool) -> bool {
    result <==> code is Some && code->Some_0@ == "relay_observer_capacity_exhausted"@
}
}
