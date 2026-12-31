//! Operator admission, identity, and private audit projection.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admin_access_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CommandAdmissionError<E, B> {
    Authority(E),
    Body(B),
    ServiceUnavailable,
}

/// Runtime changes admit authority, then decoding, then the service.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_admission_rule(authority, body, service, result)))]
pub fn command_admission<B, S, E, BE>(
    authority: Result<(), E>,
    body: Result<B, BE>,
    service: Option<S>,
) -> Result<(B, S), CommandAdmissionError<E, BE>> {
    if let Err(error) = authority {
        return Err(CommandAdmissionError::Authority(error));
    }
    let body = match body {
        Ok(body) => body,
        Err(error) => return Err(CommandAdmissionError::Body(error)),
    };
    match service {
        Some(service) => Ok((body, service)),
        None => Err(CommandAdmissionError::ServiceUnavailable),
    }
}

/// An absent observation source remains a legitimate unknown observation for an operator.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_observer_rule(authority, service, result)))]
pub fn runtime_observer<S, E>(
    authority: Result<(), E>,
    service: Option<S>,
) -> Result<Option<S>, E> {
    match authority {
        Ok(()) => Ok(service),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeSwitchSource {
    Retained,
    Independent,
    Delegated,
    Binding,
    IdentityProxy,
    RequestBoundRead,
}

/// The original caller and the verified context must have the same exact
/// subject and ordered capability set, and independent or retained authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_switch_caller_rule(subject, grants, context, result)))]
pub fn runtime_switch_caller(
    subject: &str,
    grants: &[u8],
    context: Option<(&str, &[u8], RuntimeSwitchSource)>,
) -> bool {
    let Some((context_subject, context_grants, source)) = context else {
        return false;
    };
    (matches!(
        source,
        RuntimeSwitchSource::Retained | RuntimeSwitchSource::Independent
    )) && subject == context_subject
        && crate::entity_tag_equal(grants, context_grants)
}

/// Only a verified reader may receive the Event Gateway projection.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_switch_reader_rule(reader, result)))]
pub fn runtime_switch_reader<T>(reader: Option<T>) -> bool {
    reader.is_some()
}

// HTTP 413, Content Too Large: RFC 9110 §15.5.14.
/// The body decoder's 413 is distinct from an invalid switch change.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures switch_oversize_rule(status, result)))]
pub fn switch_oversize(status: u16) -> bool {
    status == 413
}

/// Preserve the independent path and epoch values, with path rejection first.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures switch_receipt_id_rule(operation, epoch, result)))]
pub fn switch_receipt_id<O, E, OE, EE>(
    operation: Result<O, OE>,
    epoch: Result<E, EE>,
) -> Option<(O, E)> {
    match (operation, epoch) {
        (Ok(operation), Ok(epoch)) => Some((operation, epoch)),
        _ => None,
    }
}

/// Permit private actor information only when the audit capability is present.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_visible_rule(allowed, value, result)))]
pub fn audit_visible<T>(allowed: bool, value: T) -> Option<T> {
    if allowed {
        Some(value)
    } else {
        None
    }
}

/// Resolve actor names only when the response may publish attribution and has changes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_names_rule(allowed, change_count, result)))]
pub fn audit_names(allowed: bool, change_count: usize) -> bool {
    allowed && change_count != 0
}

/// Both independent audit and directory capability results must admit the search.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_actor_authority_rule(audit, directory, result)))]
pub fn audit_actor_authority<E>(audit: Result<(), E>, directory: Result<(), E>) -> Result<(), E> {
    match audit {
        Ok(()) => directory,
        Err(error) => Err(error),
    }
}

/// The trimmed directory search must fit its byte bound and contain no
/// Unicode control scalar (General Category Cc): https://doc.rust-lang.org/std/primitive.char.html#method.is_control.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures actor_search_rule(text, result)))]
pub fn actor_search(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() < 2 || bytes.len() > 128 {
        return false;
    }
    let mut chars = text.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes@ == text.spec_bytes(), 2 <= bytes.len() <= 128,
            inspected_actor_text(text@, vstd::std_specs::iter::IteratorSpec::remaining(&chars)),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&chars).len()
    ))]
    loop {
        let Some(character) = chars.next() else {
            return true;
        };
        let scalar = character as u32;
        if scalar <= 0x1f || (0x7f <= scalar && scalar <= 0x9f) {
            return false;
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditListView {
    Full,
    Summary,
    Requests,
}

/// Request-only audit uses summarized reads and removes private context;
/// a full read uses the full records.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_list_plan_rule(view, result)))]
pub fn audit_list_plan(view: AuditListView) -> (bool, bool) {
    match view {
        AuditListView::Full => (false, false),
        AuditListView::Summary => (true, false),
        AuditListView::Requests => (true, true),
    }
}

/// A continuation must bind the exact filter before its first separator.
/// Old unversioned cursors are accepted only for the original query surface.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_cursor_rule(cursor@, filter@, requests, channel, outcome, from, before, result)))]
pub fn audit_cursor_position(
    cursor: &[u8],
    filter: &[u8],
    requests: bool,
    channel: bool,
    outcome: bool,
    from: bool,
    before: bool,
) -> Option<usize> {
    if cursor.len() < 3 || cursor[0] != b'v' || cursor[1] != b'2' || cursor[2] != b':' {
        return if requests || channel || outcome || from || before {
            None
        } else {
            Some(0)
        };
    }
    if cursor.len() < 4 || filter.len() > cursor.len() - 4 {
        return None;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 3 <= cursor.len(), cursor[0] == b'v', cursor[1] == b'2', cursor[2] == b':',
            4 <= cursor.len(), filter.len() <= cursor.len() - 4, index <= filter.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] filter[i] != b':' && filter[i] == cursor[i+3],
        decreases filter.len() - index
    ))]
    while index < filter.len() {
        if filter[index] == b':' || filter[index] != cursor[index + 3] {
            return None;
        }
        index += 1;
    }
    if cursor[index + 3] == b':' {
        Some(index + 4)
    } else {
        None
    }
}

/// Explicit confirmation precedes service availability for a pause-now command.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PauseCommandError {
    Unconfirmed,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_command_rule(confirmed, service, result)))]
pub fn pause_command<S>(confirmed: bool, service: Option<S>) -> Result<S, PauseCommandError> {
    if !confirmed {
        return Err(PauseCommandError::Unconfirmed);
    }
    match service {
        Some(service) => Ok(service),
        None => Err(PauseCommandError::Unavailable),
    }
}
