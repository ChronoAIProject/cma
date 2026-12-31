verus! {

pub open spec fn queue_start_rule<T>(phase: &InitPhase<T>, result: &Option<InitPhase<T>>) -> bool {
    &&& result is Some <==> phase is Idle || phase is Failed
    &&& result matches Some(next) ==> next is Starting
}

pub open spec fn process_read_rule<T>(cached: &Option<T>, result: &ProcessRead<T>) -> bool {
    &&& result is WatchInitialization <==> cached is None
    &&& result matches ProcessRead::Cached(process) ==> cached == &Some(*process)
}

pub open spec fn completed_startup_rule<T>(phase: &InitPhase<T>, result: &Result<T, &str>) -> bool {
    &&& result is Ok <==> phase is Ready
    &&& result matches Ok(process) ==> phase == &InitPhase::Ready(*process)
    &&& result matches Err(message) ==> message@ == "Bridge has not been initialized"@
}

pub open spec fn process_start_rule<T>(task: &Option<T>, result: &ProcessStart<T>) -> bool {
    &&& result is Join <==> task is Some
    &&& result matches ProcessStart::Join(handle) ==> task == &Some(*handle)
}

pub open spec fn process_factory_rule<T>(factory: &Option<T>, result: &ProcessFactory<T>) -> bool {
    &&& result is Native <==> factory is None
    &&& result matches ProcessFactory::Injected(build) ==> factory == &Some(*build)
}

pub open spec fn process_publication_rule<T, E>(reply: &Result<T, E>, result: &Option<E>) -> bool {
    &&& result is Some <==> reply is Err
    &&& result matches Some(error) ==> reply == &Err(*error)
}

pub open spec fn persist_request_rule(session: &str, result: &PersistRequest<'_>) -> bool {
    &&& result.session == session
    &&& result.method@ == "thread/name/set"@
    &&& result.placeholder@ == "New Agent"@
}

pub open spec fn persist_wait_rule<T>(observed: &Option<T>, result: &PersistWait<T>) -> bool {
    &&& result is Skip <==> observed is None
    &&& result matches PersistWait::Watch(receiver) ==> observed == &Some(*receiver)
}

pub open spec fn persist_flush_budget_rule(queued: usize, result: Option<u64>) -> bool {
    result == if queued == 0 { None } else { Some(2u64) }
}

pub open spec fn session_close_steps_rule(steps: Seq<SessionCloseStep>) -> bool {
    steps == seq![SessionCloseStep::Fence, SessionCloseStep::RetireOpen, SessionCloseStep::RemoveSession,
        SessionCloseStep::AwaitPersist, SessionCloseStep::RemovePlaceholder, SessionCloseStep::Unsubscribe,
        SessionCloseStep::ReleaseFence]
}

pub open spec fn close_unsubscribe_rule<T, E>(
    process: &Result<T, E>, session: &str, result: &Option<CloseUnsubscribe<'_, T>>,
) -> bool {
    &&& result is Some <==> process is Ok
    &&& result matches Some(request) ==>
        process == &Ok(request.process) && request.session == session && request.method@ == "thread/unsubscribe"@
}

pub open spec fn session_list_query_rule(cursor: Option<&str>, result: &SessionListQuery<'_>) -> bool {
    result.method@ == "thread/list"@ && result.cursor == cursor
}

pub open spec fn session_list_rows_rule<T>(rows: Option<&[T]>, result: &[T]) -> bool {
    match rows {
        Some(rows) => result@ == rows@,
        None => result@.len() == 0,
    }
}

pub open spec fn session_list_entry_rule<T>(
    id: Option<&str>, cwd: Option<&T>, name: Option<&T>, preview: Option<&T>,
    updated: Option<&T>, result: &Option<SessionListEntry<'_, T>>,
) -> bool {
    &&& result is Some <==> id is Some
    &&& result matches Some(entry) ==> id == Some(entry.id) && entry.cwd == cwd
        && entry.updated == updated && entry.title == if name is Some { name } else { preview }
}

pub open spec fn session_list_cursor_rule<T>(observed: &ListCursor<T>, result: &Option<T>) -> bool {
    &&& result is Some <==> observed is Present
    &&& result matches Some(cursor) ==> observed == &ListCursor::Present(*cursor)
}

}
