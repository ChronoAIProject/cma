use cma_usage::{report_reservation_room, report_view_capacity, report_view_pointer, report_view_revision, ViewCapacity, ViewPointer};
use vstd::prelude::*;

verus! {

fn check_report_view_pointer() {
    let local = ViewPointer { version: Some(1), kind: Some("retained_view_v1"), principal: Some("owner"), admin: Some(false) };
    let valid = report_view_pointer(local, 1, "retained_view_v1", "owner", false);
    assert(valid); // checks report_view_pointer_rule as export_report_view_pointer with check_report_view_pointer in report_view_admission::view_admission_keeps_exact_custody_and_capacity
    let bare = ViewPointer { version: Some(1), kind: Some("retained_view_v1"), principal: Some("owner"), admin: None };
    let denied = report_view_pointer(bare, 1, "retained_view_v1", "owner", false);
    assert(!denied);
}

fn check_report_view_capacity() {
    let last = report_view_capacity(ViewCapacity::Pointers, 63, 7);
    assert(last); // checks report_view_capacity_rule as export_report_view_capacity with check_report_view_capacity in report_view_admission::view_admission_keeps_exact_custody_and_capacity
    let scope_full = report_view_capacity(ViewCapacity::Pointers, 63, 8);
    let global_full = report_view_capacity(ViewCapacity::Jobs, 512, 63);
    let last_job = report_view_capacity(ViewCapacity::Jobs, 511, 63);
    assert(!scope_full && !global_full && last_job);
}

fn check_report_reservation_room() {
    let exact = report_reservation_room(90, 100, 10);
    assert(exact); // checks report_reservation_room_rule as export_report_reservation_room with check_report_reservation_room in report_view_admission::view_admission_keeps_exact_custody_and_capacity
    let over = report_reservation_room(91, 100, 10);
    let extreme = report_reservation_room(i64::MAX, i64::MAX, 1);
    assert(!over && !extreme);
}

fn check_report_view_revision() {
    let next = report_view_revision(Some(12));
    assert(next == Some(13)); // checks report_view_revision_rule as export_report_view_revision with check_report_view_revision in report_view_admission::view_admission_keeps_exact_custody_and_capacity
    let first = report_view_revision(None);
    let overflow = report_view_revision(Some(i64::MAX));
    assert(first == Some(1) && overflow.is_none());
}

}
