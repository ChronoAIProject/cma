verus! {

pub open spec fn notification_effect_rule(fields: &NotificationFields<'_>, result: &NotificationEffect<'_>) -> bool {
    &&& result is LoginCompleted <==> fields.method@ == "account/login/completed"@
    &&& result is AccountUpdated <==> fields.method@ == "account/updated"@
    &&& result is RefreshSkills <==> fields.method@ == "skills/changed"@
    &&& result is Retire <==> fields.method@ == "thread/closed"@ && fields.thread is Some
    &&& result is DropPlaceholderIfPending <==> fields.method@ == "thread/name/updated"@
        && fields.thread is Some && (fields.thread_name matches Some(name) && name@ == "New Agent"@)
    &&& result is UpdateWorkspace <==> fields.method@ == "thread/settings/updated"@
        && fields.thread is Some && fields.cwd is Some
    &&& result matches NotificationEffect::Retire(thread) ==> fields.thread == Some(*thread)
    &&& result matches NotificationEffect::DropPlaceholderIfPending(thread) ==> fields.thread == Some(*thread)
    &&& result matches NotificationEffect::UpdateWorkspace { thread, cwd } ==>
        fields.thread == Some(*thread) && fields.cwd == Some(*cwd)
}

pub open spec fn notification_consumed_rule(effect: &NotificationEffect<'_>, removed: bool, result: bool) -> bool {
    result <==> effect is LoginCompleted || effect is AccountUpdated || effect is RefreshSkills
        || (effect is DropPlaceholderIfPending && removed)
}


pub open spec fn session_target_fields_rule(
    session: Option<&str>, selection: Option<&str>,
    result: Result<(&str, &str), SessionParameterRefusal>,
) -> bool {
    &&& result == Err(SessionParameterRefusal::Session) <==> session is None
    &&& result == Err(SessionParameterRefusal::Selection) <==> session is Some && selection is None
    &&& result is Ok <==> session is Some && selection is Some
    &&& result matches Ok((id, target)) ==> session == Some(id) && selection == Some(target)
}

pub open spec fn session_config_fields_rule(
    session: Option<&str>, selection: Option<&str>, value: Option<&str>,
    result: Result<(&str, &str, &str), SessionParameterRefusal>,
) -> bool {
    &&& result == Err(SessionParameterRefusal::Session) <==> session is None
    &&& result == Err(SessionParameterRefusal::Selection) <==> session is Some && selection is None
    &&& result == Err(SessionParameterRefusal::Value) <==> session is Some && selection is Some && value is None
    &&& result is Ok <==> session is Some && selection is Some && value is Some
    &&& result matches Ok((id, target, payload)) ==>
        session == Some(id) && selection == Some(target) && value == Some(payload)
}

pub open spec fn failure_capability(capability: Option<&str>) -> bool {
    capability matches Some(text) && text@ == "sessionFailure"@
}

pub open spec fn session_failure_capability_rule(capabilities: Seq<Option<&str>>, result: bool) -> bool {
    result <==> exists |index: int| 0 <= index < capabilities.len()
        && failure_capability(#[trigger] capabilities[index])
}

pub open spec fn session_refresh_rule(session: &str, active: bool, result: SessionRefresh<'_>) -> bool {
    if active { result == SessionRefresh::Mark(session) } else { result == SessionRefresh::Clear(session) }
}

pub open spec fn session_lookup_rule<T>(session: &str, entry: &Option<T>, result: &SessionLookup<'_, T>) -> bool {
    match entry {
        Some(value) => result == &SessionLookup::Found(*value),
        None => result == &SessionLookup::Missing(session),
    }
}

pub open spec fn session_model_source_rule(
    models: Seq<&str>, requested: &str, result: SessionModelSource<'_>,
) -> bool {
    &&& result is FetchManaged <==> forall |j: int| 0 <= j < models.len() ==> (#[trigger] models[j])@ != requested@
    &&& result matches SessionModelSource::FetchManaged { model } ==> model == requested
    &&& result matches SessionModelSource::Cached { index } ==> index < models.len()
        && models[index as int]@ == requested@
        && forall |j: int| 0 <= j < index ==> (#[trigger] models[j])@ != requested@
}


pub open spec fn session_close_identity_rule(observed: Option<&str>, result: Result<&str, &str>) -> bool {
    match observed {
        Some(id) => result == Ok(id),
        None => result matches Err(reason) && reason@ == "session/close requires sessionId"@,
    }
}

pub open spec fn session_list_title_rule<T>(name: Option<&T>, preview: Option<&T>, result: Option<&T>) -> bool {
    &&& name is Some ==> result == name
    &&& name is None ==> result == preview
}

pub open spec fn session_persist_flush_rule(queued: usize, result: bool) -> bool {
    !result <==> queued == 0
}

}

verus! {

pub open spec fn session_start_rule<T, E>(outcome: &Result<T, E>, result: &SessionStart<T, E>) -> bool {
    match outcome {
        Ok(process) => result == &SessionStart::Ready(*process),
        Err(error) => result == &SessionStart::Refuse { error: *error, reset_initialization: true },
    }
}

pub open spec fn validated_session_effort_rule(cache: Option<&[&str]>, requested: &str, result: Option<&str>) -> bool {
    let allowed = match cache {
        Some(list) => list@.len() == 0 || exists |index: int| 0 <= index < list@.len() && (#[trigger] list@[index])@ == requested@,
        None => set!["low"@, "medium"@, "high"@, "xhigh"@].contains(requested@),
    };
    &&& result is Some <==> allowed
    &&& result is Some ==> result == Some(requested)
}

pub open spec fn session_generation_close_rule(previous: u64, result: Option<u64>) -> bool {
    &&& result is None <==> previous == u64::MAX
    &&& result matches Some(next) ==> next as int == previous as int + 1
}

pub open spec fn live_provider_request_rule<T>(
    observed: &Option<T>, method: &str, result: &Option<(T, super::session_rules::ProviderRequest<'_>)>,
) -> bool {
    &&& result is Some <==> observed is Some
    &&& result matches Some((process, request)) ==>
        observed == &Some(*process) && super::session_rules::provider_request_rule(method, *request)
}

}
