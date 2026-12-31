use cma_conversation_service::relay_capacity::{
    Class, BodyBudget, local_stop_route, mixed_submission, relay_class, body_budget,
    ordinary_room, queued_permit, slot_label, capacity_refusal, admit_ordinary, serialize_ordinary,
    class_pool,
};
verus! {

pub fn check_class_pool<T>(ordinary: &T, control: &T, observer: &T) {
    let selected = class_pool(Class::Control, ordinary, control, observer);
    assert(selected == control); // checks class_pool_rule with check_class_pool in relay_capacity_boundaries
    let selected = class_pool(Class::Ordinary, ordinary, control, observer);
    assert(selected == ordinary);
    let selected = class_pool(Class::Observer, ordinary, control, observer);
    assert(selected == observer);
}

pub fn check_local_stop_route(method: &str, id: &str, action: &str) {
    let actual = local_stop_route(method, id, action);
    proof { reveal_strlit("a"); reveal_strlit("POST"); reveal_strlit("GET"); reveal_strlit("stop"); reveal_strlit("stop/"); reveal_strlit(""); }
    let sample0 = local_stop_route("POST","a","stop");
    let sample1 = local_stop_route("POST","","stop");
    let sample2 = local_stop_route("GET","b","stop");
    let sample3 = local_stop_route("POST","a","stop/");
    assert(sample0 && !sample1 && !sample2 && !sample3 && (actual <==> (id@.len() > 0 && method@ == "POST"@ && action@ == "stop"@))); // checks local_stop_route_rule with check_local_stop_route in relay_capacity_boundaries
}

pub fn check_mixed_submission(method: &str, path: &str) {
    let actual = mixed_submission(method, path);
    proof { reveal_strlit("POST"); reveal_strlit("GET"); }
    let sample0 = mixed_submission("POST","/api/v1/agui/run");
    let sample1 = mixed_submission("GET","/api/v1/agui/run");
    let sample2 = mixed_submission("POST","/api/v1/agui/run/");
    assert(sample0 && !sample1 && !sample2 && (actual <==> (path@ == "/api/v1/agui/run"@ && method@ == "POST"@))); // checks mixed_submission_rule with check_mixed_submission in relay_capacity_boundaries
}

pub fn check_relay_class(prefix: &str, method: &str, tail: &str, cancelled: Option<&str>, stop: bool) {
    let actual = relay_class(prefix, method, tail, cancelled, stop);
    proof { reveal_strlit(""); reveal_strlit("POST"); reveal_strlit("GET"); reveal_strlit("skills"); reveal_strlit("recover-worktree"); reveal_strlit("/internal/agent-manager/v1/live/"); reveal_strlit("/internal/agent-manager/v1/control/"); }
    let live = relay_class("/internal/agent-manager/v1/live/", "POST", "skills", None, false);
    let get = relay_class("", "GET", "skills", None, false);
    let queued = relay_class("", "POST", "", Some("id"), false);
    let own = relay_class("", "POST", "stop", None, true);
    assert(live is Observer && get is Ordinary && queued is Control && own is Control && (actual is Observer <==> prefix@ == "/internal/agent-manager/v1/live/"@) && (actual is Control ==> cancelled is Some || stop || prefix@ == "/internal/agent-manager/v1/control/"@ || method@ == "POST"@)); // checks relay_class_rule with check_relay_class in relay_capacity_boundaries
}

pub fn check_body_budget(mixed: bool, class: Class) {
    let actual = body_budget(mixed, class);
    let mixed_control = body_budget(true, Class::Control);
    let observer = body_budget(false, Class::Observer);
    let control = body_budget(false, Class::Control);
    assert(mixed_control is Classification && observer is Common && control is Control && (actual is Common <==> !mixed && !(class is Control)) && (actual is Classification <==> mixed)); // checks body_budget_rule with check_body_budget in relay_capacity_boundaries
}

pub fn check_ordinary_room(maximum: usize, free: usize, fallback: u16, current: Option<u16>) {
    let actual = ordinary_room(maximum, free, fallback, current);
    let inherited = ordinary_room(8, 5, 4, None);
    let reduced = ordinary_room(8, 5, 4, Some(2));
    let raised = ordinary_room(8, 5, 4, Some(6));
    assert(inherited == 1 && reduced == 0 && raised == 3 && actual <= 65535 && actual <= (if current is Some { current->Some_0 } else { fallback }) && (actual > 0 ==> actual + (if maximum >= free { maximum - free } else { 0int }) == (if current is Some { current->Some_0 } else { fallback }))); // checks ordinary_room_rule with check_ordinary_room in relay_capacity_boundaries
}

pub fn check_queued_permit(class: Class, acquired: bool) {
    let actual = queued_permit(class, acquired);
    let sample0 = queued_permit(Class::Control,false);
    let sample1 = queued_permit(Class::Ordinary,false);
    let sample2 = queued_permit(Class::Observer,false);
    let sample3 = queued_permit(Class::Control,true);
    assert(sample0 && !sample1 && !sample2 && !sample3 && (actual <==> (class is Control && !acquired))); // checks queued_permit_rule with check_queued_permit in relay_capacity_boundaries
}

pub fn check_serialize_ordinary(class: Class) {
    let actual = serialize_ordinary(class);
    let sample0 = serialize_ordinary(Class::Ordinary);
    let sample1 = serialize_ordinary(Class::Observer);
    let sample2 = serialize_ordinary(Class::Control);
    assert(sample0 && !sample1 && !sample2 && (actual <==> (!(class is Observer || class is Control)))); // checks serialize_ordinary_rule with check_serialize_ordinary in relay_capacity_boundaries
}

pub fn check_admit_ordinary(class: Class, remaining: usize) {
    let actual = admit_ordinary(class, remaining);
    let sample0 = admit_ordinary(Class::Ordinary,0);
    let sample1 = admit_ordinary(Class::Ordinary,1);
    let sample2 = admit_ordinary(Class::Control,0);
    assert(!sample0 && sample1 && sample2 && (actual <==> (!(remaining == 0 && class is Ordinary)))); // checks admit_ordinary_rule with check_admit_ordinary in relay_capacity_boundaries
}

pub fn check_slot_label(class: Class) {
    let actual = slot_label(class);
    proof { reveal_strlit("observer"); reveal_strlit("ordinary"); reveal_strlit("control"); }
    let owner = slot_label(Class::Observer);
    let normal = slot_label(Class::Ordinary);
    let command = slot_label(Class::Control);
    assert(owner@ == "observer"@ && normal@ == "ordinary"@ && command@ == "control"@ && (class is Control ==> actual@ == "control"@)); // checks slot_label_rule with check_slot_label in relay_capacity_boundaries
}

pub fn check_capacity_refusal(observer: bool, stream: u8, standard: u8) {
    let actual = capacity_refusal(observer, stream, standard);
    let observed = capacity_refusal(true, 7u8, 9u8);
    let normal = capacity_refusal(false, 7u8, 9u8);
    assert(observed == 7 && normal == 9 && actual == if observer { stream } else { standard }); // checks capacity_refusal_rule with check_capacity_refusal in relay_capacity_boundaries
}
}
