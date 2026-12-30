use crate::usage_export::completeness_rules::retained_text_matches;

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
        && retained_text_matches(pointer.kind, kind)
        && retained_text_matches(pointer.principal, principal)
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
