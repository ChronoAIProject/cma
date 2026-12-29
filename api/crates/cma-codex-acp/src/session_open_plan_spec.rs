verus! {

pub open spec fn native_open_plan<B, R>(
    pending: &PendingOpen<B, R>,
    native_kind: OpenKind,
    thread_id: Option<&str>,
    process_alive: bool,
    result: NativeOpenPlan<B, R>,
) -> bool {
    let correct_operation = (pending.kind is New && native_kind is New)
        || (!(pending.kind is New) && native_kind is Resume);
    let correct_thread = pending.thread_id.is_none()
        || (thread_id.is_some() && thread_id->Some_0@ == pending.thread_id->Some_0@);
    let expected = correct_operation && correct_thread;
    let capture = expected && process_alive && !pending.invalid && pending.native_calls == 0
        && pending.binding.is_some();
    match result {
        NativeOpenPlan::Invalidate => !expected,
        NativeOpenPlan::Count(None) => expected && !capture,
        NativeOpenPlan::Count(Some((kind, binding, carried))) => capture
            && kind == pending.kind && pending.binding == Some(binding) && carried == pending.carried,
    }
}

pub open spec fn history_read_rule(kind: OpenKind, has_inline_turns: bool, result: bool) -> bool {
    result == (!has_inline_turns && kind is Load)
}

pub open spec fn session_history_rule<T>(kind: OpenKind, read_thread: Option<T>, resume_thread: Option<T>, result: &SessionHistory<T>) -> bool {
    &&& (read_thread.is_some() ==> result.thread == read_thread)
    &&& (read_thread.is_none() ==> result.thread == resume_thread)
    &&& result.replay == (kind is Load && (read_thread.is_some() || resume_thread.is_some()))
}

pub open spec fn queued_session_rule(invalid: bool, closing: bool, expected: &SessionVersion, now: &SessionVersion, result: bool) -> bool {
    let obsolete = invalid || closing || (expected.generation, expected.instance) != (now.generation, now.instance);
    !result == obsolete
}

pub open spec fn record_workspace_rule(expected: &str, observed: Option<&str>, result: bool) -> bool {
    result == (observed.is_some() && observed->Some_0@ == expected@)
}

}
