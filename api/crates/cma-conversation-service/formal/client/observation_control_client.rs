use cma_conversation_service::observation_control::{
    approval_route, bounded_replay, events_route, follow_key, inspect_reply, observer_refusal, resume_items,
};

verus! {

pub fn check_approval_route(method: &str, path: &str) {
    let actual = approval_route(method, path);
    proof { reveal_strlit("POST"); reveal_strlit("GET"); }
    let submit = approval_route("POST", "/api/v1/agui/run");
    let read = approval_route("GET", "/api/v1/agui/run");
    assert(submit && !read && (actual <==> method@ == "POST"@ && path@ == "/api/v1/agui/run"@)); // checks approval_route_rule with check_approval_route in observation_control_boundaries
}

pub fn check_resume_items(items: Option<usize>) {
    let actual = resume_items(items);
    let single = resume_items(Some(1));
    let empty = resume_items(Some(0));
    let absent = resume_items(None);
    assert(single && !empty && !absent && (actual <==> items is Some && items->Some_0 != 0)); // checks resume_items_rule with check_resume_items in observation_control_boundaries
}

pub fn check_follow_key(name: &str) {
    let actual = follow_key(name);
    proof { reveal_strlit("follow"); reveal_strlit("Follow"); }
    let lower = follow_key("follow");
    let upper = follow_key("Follow");
    assert(lower && !upper && (actual <==> name@ == "follow"@)); // checks follow_key_rule with check_follow_key in observation_control_boundaries
}

pub fn check_events_route(method: &str, path: &str) {
    let actual = events_route(method, path);
    proof { reveal_strlit("GET"); reveal_strlit("POST"); }
    let read = events_route("GET", "/api/v1/agui/events");
    let run = events_route("POST", "/api/v1/agui/events");
    assert(read && !run && (actual <==> method@ == "GET"@ && path@ == "/api/v1/agui/events"@)); // checks events_route_rule with check_events_route in observation_control_boundaries
}

pub fn check_bounded_replay(first: Option<&str>, second: Option<&str>) {
    let actual = bounded_replay(first, second);
    let single = bounded_replay(Some("false"), None);
    let duplicate = bounded_replay(Some("false"), Some("false"));
    let absent = bounded_replay(None, None);
    assert(single && !duplicate && !absent && (actual <==> first is Some && first->Some_0@ == "false"@ && second is None)); // checks bounded_replay_rule with check_bounded_replay in observation_control_boundaries
}

pub fn check_inspect_reply(status: u16) {
    let actual = inspect_reply(status);
    let limited = inspect_reply(429);
    let down = inspect_reply(503);
    assert(limited && !down && (actual <==> status == 429)); // checks inspect_reply_rule with check_inspect_reply in observation_control_boundaries
}

pub fn check_observer_refusal(code: Option<&str>) {
    let actual = observer_refusal(code);
    proof { reveal_strlit("relay_observer_capacity_exhausted"); reveal_strlit("input_rate_limited"); }
    let observer = observer_refusal(Some("relay_observer_capacity_exhausted"));
    let other = observer_refusal(Some("input_rate_limited"));
    let missing = observer_refusal(None);
    assert(observer && !other && !missing && (actual <==> code is Some && code->Some_0@ == "relay_observer_capacity_exhausted"@)); // checks observer_refusal_rule with check_observer_refusal in observation_control_boundaries
}
}
