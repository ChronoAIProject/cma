use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn local_stop_route_rule(method: &str, id: &str, action: &str, result: bool) -> bool {
    result <==> (id@.len() > 0 && method@ == "POST"@ && action@ == "stop"@)
}

pub open spec fn mixed_submission_rule(method: &str, path: &str, result: bool) -> bool {
    result <==> (path@ == "/api/v1/agui/run"@ && method@ == "POST"@)
}

pub open spec fn relay_class_rule(prefix: &str, method: &str, tail: &str, cancelled: Option<&str>, stop: bool, result: Class) -> bool {
    &&& (result is Observer <==> prefix@ == "/internal/agent-manager/v1/live/"@)
    &&& (result is Ordinary <==> prefix@ != "/internal/agent-manager/v1/live/"@
        && prefix@ != "/internal/agent-manager/v1/control/"@ && cancelled is None && !stop
        && (method@ != "POST"@ || (tail@ != "recover-worktree"@ && tail@ != "skills"@)))
    &&& (result is Control <==> prefix@ != "/internal/agent-manager/v1/live/"@
        && (prefix@ == "/internal/agent-manager/v1/control/"@ || cancelled is Some || stop
            || (method@ == "POST"@ && (tail@ == "skills"@ || tail@ == "recover-worktree"@))))
}

pub open spec fn body_budget_rule(mixed: bool, class: Class, result: BodyBudget) -> bool {
    &&& (result is Classification <==> mixed)
    &&& (result is Control <==> !mixed && class is Control)
    &&& (result is Common <==> !mixed && !(class is Control))
}

pub open spec fn ordinary_room_rule(maximum: usize, free: usize, fallback: u16, current: Option<u16>, result: usize) -> bool {
    let ceiling = if current is Some { current->Some_0 as int } else { fallback as int };
    let used = if free >= maximum { 0int } else { maximum - free };
    if used < ceiling { result + used == ceiling } else { result == 0 }
}

pub open spec fn queued_permit_rule(class: Class, acquired: bool, result: bool) -> bool {
    result <==> (class is Control && !acquired)
}

pub open spec fn serialize_ordinary_rule(class: Class, result: bool) -> bool {
    result <==> (!(class is Observer || class is Control))
}

pub open spec fn class_pool_rule<T>(class: Class, ordinary: &T, control: &T, observer: &T, result: &T) -> bool {
    &&& class is Ordinary ==> result == ordinary
    &&& class is Control ==> result == control
    &&& class is Observer ==> result == observer
}

pub open spec fn admit_ordinary_rule(class: Class, remaining: usize, result: bool) -> bool {
    result <==> (!(remaining == 0 && class is Ordinary))
}

pub open spec fn slot_label_rule(class: Class, result: &'static str) -> bool {
    (class is Observer ==> result@ == "observer"@) && (class is Ordinary ==> result@ == "ordinary"@) && (class is Control ==> result@ == "control"@)
}

pub open spec fn capacity_refusal_rule<T>(observer: bool, stream: T, standard: T, result: T) -> bool {
    (observer ==> result == stream) && (!observer ==> result == standard)
}
}
