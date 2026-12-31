//! Identity and execution plans for native process startup and session lifecycle.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_rules_spec.rs");

use super::session_rules::{init_process, init_should_queue, InitPhase};

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queue_start_rule(phase, &result)))]
pub fn queue_start<T>(phase: &InitPhase<T>) -> Option<InitPhase<T>> {
    if init_should_queue(phase) {
        Some(InitPhase::Starting)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProcessRead<T> {
    Cached(T),
    WatchInitialization,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures process_read_rule(&cached, &result)))]
pub fn process_read<T>(cached: Option<T>) -> ProcessRead<T> {
    match cached {
        Some(process) => ProcessRead::Cached(process),
        None => ProcessRead::WatchInitialization,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const UNINITIALIZED_PROCESS: &str = "Bridge has not been initialized";

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completed_startup_rule(&phase, &result)))]
pub fn completed_startup<T>(phase: InitPhase<T>) -> Result<T, &'static str> {
    match init_process(phase) {
        Some(process) => Ok(process),
        None => Err(UNINITIALIZED_PROCESS),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProcessStart<T> {
    Join(T),
    Start,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures process_start_rule(&task, &result)))]
pub fn process_start<T>(task: Option<T>) -> ProcessStart<T> {
    match task {
        Some(task) => ProcessStart::Join(task),
        None => ProcessStart::Start,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProcessFactory<T> {
    Injected(T),
    Native,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures process_factory_rule(&factory, &result)))]
pub fn process_factory<T>(factory: Option<T>) -> ProcessFactory<T> {
    match factory {
        Some(factory) => ProcessFactory::Injected(factory),
        None => ProcessFactory::Native,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures process_publication_rule(&reply, &result)))]
pub fn process_publication<T, E>(reply: Result<T, E>) -> Option<E> {
    match reply {
        Ok(_) => None,
        Err(error) => Some(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PersistRequest<'a> {
    pub session: &'a str,
    pub method: &'static str,
    pub placeholder: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures persist_request_rule(session, &result)))]
pub fn persist_request(session: &str) -> PersistRequest<'_> {
    PersistRequest {
        session,
        method: "thread/name/set",
        placeholder: "New Agent",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PersistWait<T> {
    Watch(T),
    Skip,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures persist_wait_rule(&observed, &result)))]
pub fn persist_wait<T>(observed: Option<T>) -> PersistWait<T> {
    match observed {
        Some(receiver) => PersistWait::Watch(receiver),
        None => PersistWait::Skip,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures persist_flush_budget_rule(queued, result)))]
pub fn persist_flush_budget(queued: usize) -> Option<u64> {
    if super::session_notification::wait_for_persist_flush(queued) {
        Some(2)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SessionCloseStep {
    Fence,
    RetireOpen,
    RemoveSession,
    AwaitPersist,
    RemovePlaceholder,
    Unsubscribe,
    ReleaseFence,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_close_steps_rule(result@)))]
pub fn session_close_steps() -> [SessionCloseStep; 7] {
    [
        SessionCloseStep::Fence,
        SessionCloseStep::RetireOpen,
        SessionCloseStep::RemoveSession,
        SessionCloseStep::AwaitPersist,
        SessionCloseStep::RemovePlaceholder,
        SessionCloseStep::Unsubscribe,
        SessionCloseStep::ReleaseFence,
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CloseUnsubscribe<'a, T> {
    pub process: T,
    pub session: &'a str,
    pub method: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures close_unsubscribe_rule(&process, session, &result)))]
pub fn close_unsubscribe<T, E>(
    process: Result<T, E>,
    session: &str,
) -> Option<CloseUnsubscribe<'_, T>> {
    match process {
        Ok(process) => Some(CloseUnsubscribe {
            process,
            session,
            method: "thread/unsubscribe",
        }),
        Err(_) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SessionListQuery<'a> {
    pub method: &'static str,
    pub cursor: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_list_query_rule(cursor, &result)))]
pub fn session_list_query(cursor: Option<&str>) -> SessionListQuery<'_> {
    SessionListQuery {
        method: "thread/list",
        cursor,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_list_rows_rule(rows, result)))]
pub fn session_list_rows<T>(rows: Option<&[T]>) -> &[T] {
    match rows {
        Some(rows) => rows,
        None => &[],
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SessionListEntry<'a, T> {
    pub id: &'a str,
    pub cwd: Option<&'a T>,
    pub title: Option<&'a T>,
    pub updated: Option<&'a T>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_list_entry_rule(id, cwd, name, preview, updated, &result)))]
pub fn session_list_entry<'a, T>(
    id: Option<&'a str>,
    cwd: Option<&'a T>,
    name: Option<&'a T>,
    preview: Option<&'a T>,
    updated: Option<&'a T>,
) -> Option<SessionListEntry<'a, T>> {
    match id {
        Some(id) => Some(SessionListEntry {
            id,
            cwd,
            title: super::session_notification::session_list_title(name, preview),
            updated,
        }),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ListCursor<T> {
    Absent,
    Null,
    Present(T),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_list_cursor_rule(&observed, &result)))]
pub fn session_list_cursor<T>(observed: ListCursor<T>) -> Option<T> {
    match observed {
        ListCursor::Absent | ListCursor::Null => None,
        ListCursor::Present(cursor) => Some(cursor),
    }
}
