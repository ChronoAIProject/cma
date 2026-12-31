verus! {

pub open spec fn native_open_effects_rule(
    thread: Option<&str>,
    process_alive: bool,
    closed: bool,
    result: &NativeOpenEffects<'_>,
) -> bool {
    &&& result.remove_thread == thread
    &&& result.alive <==> process_alive && !closed
}

pub open spec fn keep_open_record_rule(stored: &str, removed: &str, result: bool) -> bool {
    result <==> stored@ != removed@
}

pub open spec fn native_open_count_rule(previous: usize, result: usize) -> bool {
    if previous == usize::MAX { result == previous } else { result as int == previous as int + 1 }
}

pub open spec fn session_load_plan_rule(kind: OpenKind, startup_verify: Option<bool>, result: &SessionLoadPlan) -> bool {
    &&& result.fetch_models <==> startup_verify != Some(true)
    &&& result.defer_metadata <==> startup_verify != Some(true)
    &&& result.publish_history <==> kind is Load
}

pub open spec fn opened_thread_rule<T>(history: Option<T>, resumed: Option<T>, result: Option<T>) -> bool {
    &&& history is Some ==> result == history
    &&& history is None ==> result == resumed
}

pub open spec fn configured_provider_rule(raw: Option<&str>, result: Option<&str>) -> bool {
    &&& result is Some <==> (raw matches Some(name) && name@.len() > 0)
    &&& result matches Some(name) ==> raw == Some(name)
}

pub open spec fn session_title_rule(raw: Option<&str>, result: bool) -> bool {
    result <==> (raw matches Some(title) && title@.len() > 0 && title@ != "New Agent"@)
}

}
