#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_view_admission_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ViewPointer<'a> {
    pub version: Option<i64>,
    pub kind: Option<&'a str>,
    pub principal: Option<&'a str>,
    pub admin: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_view_pointer_rule(pointer, version, kind, principal, admin, result)
))]
pub fn report_view_pointer(
    pointer: ViewPointer<'_>,
    version: i64,
    kind: &str,
    principal: &str,
    admin: bool,
) -> bool {
    pointer.version == Some(version)
        && matches!(pointer.kind, Some(actual) if actual == kind)
        && matches!(pointer.principal, Some(actual) if actual == principal)
        && pointer.admin == Some(admin)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ViewCapacity {
    Pointers,
    Jobs,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_view_capacity_rule(kind, global, tenant, result)
))]
pub fn report_view_capacity(kind: ViewCapacity, global: u64, tenant: u64) -> bool {
    match kind {
        ViewCapacity::Pointers => global < 64 && tenant < 8,
        ViewCapacity::Jobs => global < 512 && tenant < 64,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_reservation_room_rule(held, cap, requested, result)
))]
/// The reservation fits when the resulting usage is at most the cap.
pub fn report_reservation_room(held: i64, cap: i64, requested: i64) -> bool {
    let total = held as i128 + requested as i128;
    total <= cap as i128
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_view_revision_rule(previous, result)
))]
pub fn report_view_revision(previous: Option<i64>) -> Option<i64> {
    previous.unwrap_or(0).checked_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ActiveView<'a> {
    NoJob,
    Job(&'a str),
    Malformed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures active_view_rule(stored, result)))]
pub fn active_view(stored: Option<Option<&str>>) -> ActiveView<'_> {
    match stored {
        None => ActiveView::NoJob,
        Some(Some(id)) => ActiveView::Job(id),
        Some(None) => ActiveView::Malformed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures view_expires_rule(at, retained, result)))]
pub fn view_expires(at: u64, retained: u64) -> Option<u64> {
    at.checked_add(retained)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pointer_expires_rule(retained, result)))]
pub fn pointer_expires(retained: u64) -> Option<u64> {
    retained.checked_add(86_400)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures view_poll_prefix_rule(admin, result)))]
pub fn view_poll_prefix(admin: bool) -> &'static str {
    if admin {
        "/api/v1/admin/usage/metrics"
    } else {
        "/api/v1/usage/metrics"
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures view_queue_room_rule(queued, cap, result)))]
pub fn view_queue_room(queued: u64, cap: u64) -> bool {
    queued < cap
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures view_cutoff_rule(at, delay, result)))]
pub fn view_cutoff(at: u64, delay: u64) -> u64 {
    at.saturating_sub(delay)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures view_scope_matches_rule(
    requested, requested_admin, actual, actual_admin, result,
)))]
pub fn view_scope_matches(
    requested: &str,
    requested_admin: bool,
    actual: &str,
    actual_admin: bool,
) -> bool {
    requested_admin == actual_admin && requested == actual
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures view_key_matches_rule(requested, actual, result)))]
pub fn view_key_matches(requested: &str, actual: &str) -> bool {
    requested == actual
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures view_window_matches_rule(duration, from, to, result)))]
pub fn view_window_matches(duration: Option<u64>, from: u64, to: u64) -> bool {
    match duration {
        None => true,
        Some(duration) => to.checked_sub(from) == Some(duration),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ViewWrite<'a> {
    pub key: &'a str,
    pub revision: i64,
    pub job_id: &'a str,
    pub principal: &'a str,
    pub admin: bool,
    pub created_at: i64,
    pub retain_until: i64,
    pub reserved_bytes: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures view_write_rule(
    key, revision, id, scope, at, retained, reservation, &result,
)))]
pub fn view_write<'a>(
    key: &'a str,
    revision: i64,
    id: &'a str,
    scope: (&'a str, bool),
    at: u64,
    retained: u64,
    reservation: i64,
) -> ViewWrite<'a> {
    ViewWrite {
        key,
        revision,
        job_id: id,
        principal: scope.0,
        admin: scope.1,
        created_at: at as i64,
        retain_until: retained as i64,
        reserved_bytes: reservation,
    }
}
