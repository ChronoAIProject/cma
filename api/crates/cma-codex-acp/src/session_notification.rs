//! Route the decoded provider notice to the bridge's session effect.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("session_notification_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NotificationEffect<'a> {
    Retire(&'a str),
    LoginCompleted,
    AccountUpdated,
    RefreshSkills,
    DropPlaceholderIfPending(&'a str),
    UpdateWorkspace { thread: &'a str, cwd: &'a str },
    Forward,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NotificationFields<'a> {
    pub method: &'a str,
    pub thread: Option<&'a str>,
    pub thread_name: Option<&'a str>,
    pub cwd: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures notification_effect_rule(&fields, &result)))]
pub fn notification_effect(fields: NotificationFields<'_>) -> NotificationEffect<'_> {
    if fields.method == "account/login/completed" {
        return NotificationEffect::LoginCompleted;
    }
    if fields.method == "account/updated" {
        return NotificationEffect::AccountUpdated;
    }
    if fields.method == "skills/changed" {
        return NotificationEffect::RefreshSkills;
    }
    if let Some(thread) = fields.thread {
        if fields.method == "thread/closed" {
            return NotificationEffect::Retire(thread);
        }
        if fields.method == "thread/name/updated"
            && matches!(fields.thread_name, Some(name) if name == "New Agent")
        {
            return NotificationEffect::DropPlaceholderIfPending(thread);
        }
        if fields.method == "thread/settings/updated" {
            if let Some(cwd) = fields.cwd {
                return NotificationEffect::UpdateWorkspace { thread, cwd };
            }
        }
    }
    NotificationEffect::Forward
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures notification_consumed_rule(&effect, pending_name_removed, result)))]
pub fn notification_consumed(effect: &NotificationEffect<'_>, pending_name_removed: bool) -> bool {
    match effect {
        NotificationEffect::LoginCompleted
        | NotificationEffect::AccountUpdated
        | NotificationEffect::RefreshSkills => true,
        NotificationEffect::DropPlaceholderIfPending(_) => pending_name_removed,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SessionParameterRefusal {
    Session,
    Selection,
    Value,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_target_fields_rule(session, selection, result)))]
pub fn session_target_fields<'a>(
    session: Option<&'a str>, selection: Option<&'a str>,
) -> Result<(&'a str, &'a str), SessionParameterRefusal> {
    let session = session.ok_or(SessionParameterRefusal::Session)?;
    let selection = selection.ok_or(SessionParameterRefusal::Selection)?;
    Ok((session, selection))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_config_fields_rule(session, selection, value, result)))]
pub fn session_config_fields<'a>(
    session: Option<&'a str>, selection: Option<&'a str>, value: Option<&'a str>,
) -> Result<(&'a str, &'a str, &'a str), SessionParameterRefusal> {
    let (session, selection) = session_target_fields(session, selection)?;
    let value = value.ok_or(SessionParameterRefusal::Value)?;
    Ok((session, selection, value))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_failure_capability_rule(capabilities@, result)))]
pub fn session_failure_capability(capabilities: &[Option<&str>]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= capabilities.len(),
            forall |j: int| 0 <= j < index ==> !failure_capability(#[trigger] capabilities@[j]),
        decreases capabilities.len() - index
    ))]
    while index < capabilities.len() {
        if matches!(capabilities[index], Some(name) if name == "sessionFailure") {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SessionRefresh<'a> {
    Mark(&'a str),
    Clear(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_refresh_rule(session, active, result)))]
pub fn session_refresh(session: &str, active: bool) -> SessionRefresh<'_> {
    if active { SessionRefresh::Mark(session) } else { SessionRefresh::Clear(session) }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SessionLookup<'a, T> {
    Found(T),
    Missing(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_lookup_rule(session, &entry, &result)))]
pub fn session_lookup<T>(session: &str, entry: Option<T>) -> SessionLookup<'_, T> {
    match entry {
        Some(entry) => SessionLookup::Found(entry),
        None => SessionLookup::Missing(session),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SessionModelSource<'a> {
    Cached { index: usize },
    FetchManaged { model: &'a str },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_model_source_rule(models@, requested, result)))]
pub fn session_model_source<'a>(models: &[&str], requested: &'a str) -> SessionModelSource<'a> {
    match crate::session_rules::first_exact_name(models, requested) {
        Some(index) => SessionModelSource::Cached { index },
        None => SessionModelSource::FetchManaged { model: requested },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_close_identity_rule(observed, result)))]
pub fn session_close_identity(observed: Option<&str>) -> Result<&str, &'static str> {
    observed.ok_or("session/close requires sessionId")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_list_title_rule(name, preview, result)))]
pub fn session_list_title<'a, T>(name: Option<&'a T>, preview: Option<&'a T>) -> Option<&'a T> {
    match name {
        Some(name) => Some(name),
        None => preview,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_persist_flush_rule(queued, result)))]
pub fn wait_for_persist_flush(queued: usize) -> bool {
    queued != 0
}


#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SessionStart<T, E> {
    Ready(T),
    Refuse { error: E, reset_initialization: bool },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_start_rule(&outcome, &result)))]
pub fn session_start<T, E>(outcome: Result<T, E>) -> SessionStart<T, E> {
    match outcome {
        Ok(process) => SessionStart::Ready(process),
        Err(error) => SessionStart::Refuse { error, reset_initialization: true },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures validated_session_effort_rule(cache, requested, result)))]
pub fn validated_session_effort<'a>(cache: Option<&[&str]>, requested: &'a str) -> Option<&'a str> {
    if super::session_rules::allows_reasoning_effort(cache, requested) {
        Some(requested)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_generation_close_rule(previous, result)))]
pub fn session_generation_after_close(previous: u64) -> Option<u64> {
    if previous == u64::MAX {
        None
    } else {
        Some(previous + 1)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_provider_request_rule(&observed, method, &result)))]
pub fn live_provider_request<'a, T>(
    observed: Option<T>, method: &'a str,
) -> Option<(T, super::session_rules::ProviderRequest<'a>)> {
    match observed {
        Some(process) => Some((process, super::session_rules::provider_request(method))),
        None => None,
    }
}

#[cfg(test)]
#[path = "session_notification_tests.rs"]
mod tests;
