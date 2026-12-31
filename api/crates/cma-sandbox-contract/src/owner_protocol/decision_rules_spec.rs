use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn receiver_incarnation_rule(
    runtime: &str, pod: &str, container: Option<&str>, restarts: Option<i32>,
    result: Option<(&str, i32)>,
) -> bool {
    let fields = container.is_some() && restarts.is_some()
        && restarts->Some_0 >= 0
        && 1 <= runtime.spec_bytes().len() <= 512
        && 1 <= pod.spec_bytes().len() <= 512
        && 1 <= container->Some_0.spec_bytes().len() <= 512;
    match result {
        Some((id, count)) => fields && id@ == container->Some_0@ && count == restarts->Some_0,
        None => !fields,
    }
}

pub open spec fn receiver_key(
    runtime: &str, pod: &str, container: Option<&str>, restarts: Option<i32>,
    result: Option<(&str, &str, &str, i32)>,
) -> bool {
    match result {
        Some((handle, uid, id, count)) => {
            &&& handle@ == runtime@
            &&& uid@ == pod@
            &&& receiver_incarnation_rule(runtime, pod, container, restarts, Some((id, count)))
        },
        None => receiver_incarnation_rule(runtime, pod, container, restarts, None),
    }
}

pub open spec fn overlapping_negotiations(uncertain: bool, active: usize) -> bool {
    !(!uncertain && active == 0)
}

pub open spec fn confirmation_evidence(previous: bool, observed: bool, uncertain: bool) -> bool {
    !(!previous && !observed && !uncertain)
}

pub open spec fn receiver_history_capacity(count: usize, same_receiver: bool) -> bool {
    !(64 <= count && !same_receiver)
}

pub open spec fn receiver_history_update(
    count: usize, history: Option<(bool, bool)>, succeeded: bool, result: Option<(bool, bool)>,
) -> bool {
    match history {
        Some(entry) => result == Some((true, entry.1 || succeeded)),
        None => if count >= 64 { result is None } else { result == Some((true, succeeded)) },
    }
}

pub open spec fn initial_failure_slot<T>(current: Option<&T>) -> bool {
    current is None
}

pub open spec fn receiver_confirmation(previous: (bool, bool), succeeded: bool, result: (bool, bool)) -> bool {
    result.0 && (result.1 <==> previous.1 || succeeded)
}

pub open spec fn receiver_snapshot(
    first: (bool, bool), history: (bool, bool), uncertain: bool, result: (bool, bool),
) -> bool {
    &&& (result.0 <==> first.0 || history.0 || uncertain)
    &&& (result.1 <==> first.1 || history.1 || uncertain)
}

pub open spec fn failure_history_lookup(
    first: (bool, bool), lookup: Option<(bool, bool)>, uncertain: bool, result: (bool, bool),
) -> bool {
    &&& (result.0 <==> first.0 || uncertain || (lookup is Some && (lookup->Some_0).0))
    &&& (result.1 <==> first.1 || uncertain || (lookup is Some && (lookup->Some_0).1))
}

pub open spec fn confirmation_entry_rule<T>(
    receiver: Option<&T>, count: usize, history: Option<(bool, bool)>,
    succeeded: bool, result: Option<(&T, (bool, bool))>,
) -> bool {
    match (receiver, result) {
        (Some(original), Some((key, updated))) =>
            key == original && receiver_history_update(count, history, succeeded, Some(updated)),
        (Some(_), None) => receiver_history_update(count, history, succeeded, None),
        (None, _) => result is None,
    }
}


pub open spec fn begin_negotiation_rule(uncertain: bool, active: usize, plan: (bool, Option<usize>)) -> bool {
    &&& (plan.0 <==> uncertain || active > 0)
    &&& (plan.1.is_some() <==> active < usize::MAX)
    &&& (plan.1.is_some() ==> plan.1.unwrap() as int == active as int + 1)
}

pub open spec fn end_negotiation_rule(active: usize, next: Option<usize>) -> bool {
    &&& (next.is_some() <==> active > 0)
    &&& (next.is_some() ==> next.unwrap() as int + 1 == active as int)
}

}
