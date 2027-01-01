verus! {

pub open spec fn readiness_watch_name_nonempty_rule(name: &str, result: bool) -> bool {
    result <==> name@.len() != 0
}

pub open spec fn readiness_watch_selector_char_rule(code: u32, result: bool) -> bool {
    !result <==> code <= 31 || 127 <= code && code <= 159
        || code == 44 || code == 61 || code == 92 || code == 47
}

pub open spec fn readiness_watch_selector_prefix(name: Seq<char>, rest: Seq<char>) -> bool {
    let consumed = name.len() - rest.len();
    &&& 0 < name.len()
    &&& 0 <= consumed <= name.len()
    &&& rest =~= name.skip(consumed)
    &&& forall |i: int| 0 <= i < consumed ==>
        readiness_watch_selector_char_rule((#[trigger] name[i]) as u32, true)
}

pub open spec fn readiness_watch_selector_rule(name: Seq<char>, result: bool) -> bool {
    result <==> 0 < name.len() && forall |i: int| 0 <= i < name.len() ==>
        readiness_watch_selector_char_rule((#[trigger] name[i]) as u32, true)
}

pub open spec fn readiness_watch_resource_version_rule(
    observed: Option<&str>, result: Option<&str>,
) -> bool {
    match observed {
        Some(version) if version@.len() != 0 => result == observed,
        _ => result is None,
    }
}

pub open spec fn readiness_watch_version_expired_rule(code: u16, result: bool) -> bool {
    result <==> code == 410
}

pub open spec fn readiness_watch_exact_name_rule(observed: &str, expected: &str, result: bool) -> bool {
    result <==> observed@ == expected@
}

pub open spec fn readiness_watch_initial_bookmark_rule(annotation: Option<&str>, result: bool) -> bool {
    result <==> annotation.is_some() && annotation.unwrap()@ == "true"@
}

pub open spec fn readiness_watch_clear_checkpoint_rule(expired: bool, waiting_initial: bool, result: bool) -> bool {
    !result <==> !expired && !waiting_initial
}

pub open spec fn readiness_watch_deleted_changed_rule(had_current: bool, was_synced: bool, result: bool) -> bool {
    !result <==> !had_current && was_synced
}

pub open spec fn readiness_watch_new_incarnation_rule(
    previous: Option<(Option<&str>, Option<i64>)>,
    uid: Option<&str>,
    generation: Option<i64>,
    result: bool,
) -> bool {
    !result <==> previous.is_some()
        && previous.unwrap().1 == generation
        && match (previous.unwrap().0, uid) {
            (None, None) => true,
            (Some(old), Some(current)) => old@ == current@,
            _ => false,
        }
}

pub open spec fn readiness_watch_timeout_secs_rule(seconds: u64, result: u32) -> bool {
    &&& 1 <= result <= 290
    &&& seconds < 1 ==> result == 1
    &&& 1 <= seconds <= 290 ==> result == seconds
    &&& seconds > 290 ==> result == 290
}

pub open spec fn readiness_watch_bookmark_rule(waiting: bool, synced: bool, initial_end: bool, result: (bool, bool, bool)) -> bool {
    let complete = waiting && initial_end;
    &&& (result.0 <==> waiting && !initial_end)
    &&& (result.1 <==> synced || complete)
    &&& (result.2 <==> complete && !synced)
}

pub open spec fn readiness_watch_error_rule<E>(error: E, transient: bool, result: Result<(), E>) -> bool {
    (transient ==> result == Ok(())) && (!transient ==> result == Err(error))
}

}
