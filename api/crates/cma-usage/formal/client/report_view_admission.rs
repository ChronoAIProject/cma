use cma_usage::report_view_admission_rules::*;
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


fn check_active_view(id: &str) {
    let ready = active_view(Some(Some(id)));
    assert(ready matches ActiveView::Job(value) && value@ == id@); // checks active_view_rule as export_active_view with check_active_view in report_view_admission::view_admission_keeps_exact_custody_and_capacity
    let absent = active_view(None);
    let malformed = active_view(Some(None));
    assert(absent is NoJob && malformed is Malformed);
}

fn check_view_expiry() {
    let ready = view_expires(100, 31);
    assert(ready == Some(131)); // checks view_expires_rule as export_view_expires with check_view_expiry in report_view_admission::view_admission_keeps_exact_custody_and_capacity
    let overflow = view_expires(u64::MAX, 1);
    assert(overflow.is_none());
}

fn check_pointer_expiry() {
    let ready = pointer_expires(120);
    assert(ready == Some(86_520)); // checks pointer_expires_rule as export_pointer_expires with check_pointer_expiry in report_view_admission::view_admission_keeps_exact_custody_and_capacity
    let overflow = pointer_expires(u64::MAX);
    assert(overflow.is_none());
}

fn check_view_prefix() {
    let admin = view_poll_prefix(true);
    assert(admin@ == "/api/v1/admin/usage/metrics"@); // checks view_poll_prefix_rule as export_view_poll_prefix with check_view_prefix in report_view_admission::view_admission_keeps_exact_custody_and_capacity
    let personal = view_poll_prefix(false);
    assert(personal@ == "/api/v1/usage/metrics"@);
}

fn check_view_queue(cap: u64) {
    let full = view_queue_room(cap, cap);
    assert(!full); // checks view_queue_room_rule as export_view_queue_room with check_view_queue in report_view_admission::view_admission_keeps_exact_custody_and_capacity
    let next = view_queue_room(4, 5);
    assert(next);
}

fn check_view_cutoff() {
    let ready = view_cutoff(120, 90);
    assert(ready == 30); // checks view_cutoff_rule as export_view_cutoff with check_view_cutoff in report_view_admission::view_admission_keeps_exact_custody_and_capacity
    let before = view_cutoff(89, 90);
    assert(before == 0);
}

fn check_view_scope(subject: &str, observed: &str) {
    let exact = view_scope_matches(subject, true, observed, true);
    assert(exact == (subject@ == observed@)); // checks view_scope_matches_rule as export_view_scope_matches with check_view_scope in report_view_admission::view_admission_keeps_exact_custody_and_capacity
    let wrong_role = view_scope_matches(subject, true, subject, false);
    assert(!wrong_role);
}

fn check_view_key(key: &str, observed: &str) {
    let exact = view_key_matches(key, observed);
    assert(exact == (key@ == observed@)); // checks view_key_matches_rule as export_view_key_matches with check_view_key in report_view_admission::view_admission_keeps_exact_custody_and_capacity
    let same = view_key_matches(key, key);
    assert(same);
}

fn check_view_window() {
    let rolling = view_window_matches(Some(60), 101, 161);
    assert(rolling); // checks view_window_matches_rule as export_view_window_matches with check_view_window in report_view_admission::view_admission_keeps_exact_custody_and_capacity
    let short = view_window_matches(Some(60), 101, 160);
    let custom = view_window_matches(None, 161, 101);
    assert(!short && custom);
}

fn check_view_write(key: &str, id: &str, principal: &str) {
    let planned = view_write(key, 19, id, (principal, true), 120, 240, 512);
    assert(planned.key@ == key@ && planned.job_id@ == id@ && planned.principal@ == principal@); // checks view_write_rule as export_view_write with check_view_write in report_view_admission::view_admission_keeps_exact_custody_and_capacity
    assert(planned.revision == 19 && planned.admin);
    assert(planned.created_at == 120 && planned.retain_until == 240 && planned.reserved_bytes == 512);
    let personal = view_write(key, 20, id, (principal, false), 121, 241, 256);
    assert(!personal.admin && personal.revision == 20 && personal.reserved_bytes == 256);
}
}
