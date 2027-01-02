use cma_usage::report_snapshot::*;
use vstd::prelude::*;

verus! {

fn check_report_snapshot_error() {
    let expired = snapshot_error(SnapshotError::Expired);
    assert(expired is Expired); // checks report_snapshot_error_rule as report_snapshot_error with check_report_snapshot_error in report_snapshot::report_snapshot_preserves_lifetime_precedence
    let unavailable = snapshot_error(SnapshotError::Unavailable);
    assert(unavailable is Unavailable);
}

fn check_initial_lifetime(expires: u64, now: u64) {
    let malformed = initial_lifetime(expires, now, RetirementDeadline::Invalid, now);
    assert(malformed is Err && malformed->Err_0 is Unavailable);
    let expired = initial_lifetime(20, 19, RetirementDeadline::At(30), 30);
    let live = initial_lifetime(20, 19, RetirementDeadline::At(30), 29);
    assert(expired is Err && expired->Err_0 is Expired);
    assert(live is Ok); // checks initial_lifetime_rule as report_snapshot_initial_lifetime with check_initial_lifetime in report_snapshot::report_snapshot_preserves_lifetime_precedence
}

fn check_retained_lifetime(expires: u64, now: u64) {
    let retired = retained_lifetime(true, expires, now, RetirementDeadline::Invalid);
    assert(retired is Err && retired->Err_0 is Expired); // checks retained_lifetime_rule as report_snapshot_retained_lifetime with check_retained_lifetime in report_snapshot::report_snapshot_preserves_lifetime_precedence
    let malformed = retained_lifetime(false, 20, 19, RetirementDeadline::Invalid);
    let inclusive = retained_lifetime(false, 20, 19, RetirementDeadline::At(19));
    let live = retained_lifetime(false, 20, 19, RetirementDeadline::At(20));
    assert(malformed is Err && malformed->Err_0 is Unavailable);
    assert(inclusive is Err && inclusive->Err_0 is Expired);
    assert(live is Ok);
}

fn check_report_snapshot_kind() {
    let malformed = report_snapshot_kind(Some(None));
    assert(malformed is Foreign); // checks report_snapshot_kind_rule as report_snapshot_kind with check_report_snapshot_kind in report_snapshot::snapshot_fields_distinguish_missing_and_malformed_bson
    let absent = report_snapshot_kind(None);
    let retained = report_snapshot_kind(Some(Some("retained_view_v1")));
    assert(absent is Ordinary && retained is Retained);
}

fn check_report_snapshot_state() {
    proof {
        reveal_strlit("ready");
        reveal_strlit("view_ready");
        assert("ready"@.len() != "view_ready"@.len());
    }
    let view = report_snapshot_state(Some("view_ready"));
    assert(view is ViewReady); // checks report_snapshot_state_rule as report_snapshot_state with check_report_snapshot_state in report_snapshot::snapshot_fields_distinguish_missing_and_malformed_bson
    let ordinary = report_snapshot_state(Some("ready"));
    let invalid = report_snapshot_state(None);
    assert(ordinary is Ready && invalid is Other);
}

fn check_report_snapshot_retired() {
    let view = report_snapshot_retired(Some("view_retired"));
    assert(view); // checks report_snapshot_retired_rule as report_snapshot_retired with check_report_snapshot_retired in report_snapshot::report_lifetime_checks_deadlines_inclusively_and_rejects_retirement
    let ordinary = report_snapshot_retired(Some("retired"));
    let invalid = report_snapshot_retired(None);
    assert(ordinary && !invalid);
}

fn check_report_snapshot_deadline(at: i64) {
    let accepted = report_snapshot_deadline(Some(Some(at)));
    assert(accepted matches RetirementDeadline::At(deadline) && deadline == at); // checks report_snapshot_deadline_rule as report_snapshot_deadline with check_report_snapshot_deadline in report_snapshot::snapshot_fields_distinguish_missing_and_malformed_bson
    let invalid = report_snapshot_deadline(Some(None));
    let absent = report_snapshot_deadline(None);
    assert(invalid is Invalid && absent is Absent);
}

fn view_descriptor() -> (descriptor: SnapshotDescriptor)
    ensures descriptor.status_ready, descriptor.complete, descriptor.has_summary, descriptor.expires == 23
{
    SnapshotDescriptor { status_ready: true, complete: true, has_summary: true, expires: 23 }
}

fn check_ready_snapshot(expires: i64) {
    let view = ReadyJob {
        state: ReadyState::ViewReady, lease_until: Some(0),
        generation: Some(3), logical_expires_at: Some(23), retain_until: Some(Some(expires)),
    };
    let descriptor = view_descriptor();
    let accepted = ready_job(&view, &descriptor, true);
    assert(accepted <==> expires == 23); // checks ready_job_rule as report_snapshot_ready_job with check_ready_snapshot in report_snapshot::report_snapshot_requires_exact_retained_authority
    let wrong_basis = ready_job(&view, &descriptor, false);
    assert(!wrong_basis);
    let exact = ReadyJob {
        state: ReadyState::ViewReady, lease_until: Some(0),
        generation: Some(2), logical_expires_at: Some(23), retain_until: Some(Some(23)),
    };
    let accepted = ready_job(&exact, &descriptor, true);
    assert(accepted);
}

fn check_retained_namespace() {
    let ordinary = ReadyJob {
        state: ReadyState::Ready, lease_until: Some(8),
        generation: None, logical_expires_at: None, retain_until: None,
    };
    let descriptor = view_descriptor();
    let actual = retained_namespace(SnapshotKind::Ordinary, &ordinary, &descriptor);
    assert(actual is Ok && actual->Ok_0 is Ordinary); // checks retained_namespace_rule as report_snapshot_retained_namespace with check_retained_namespace in report_snapshot::report_snapshot_requires_exact_retained_authority
    let malformed_view = retained_namespace(SnapshotKind::Retained, &ordinary, &descriptor);
    let foreign = retained_namespace(SnapshotKind::Foreign, &ordinary, &descriptor);
    assert(malformed_view is Err && malformed_view->Err_0 is Unavailable);
    assert(foreign is Err && foreign->Err_0 is Unavailable);
}

fn check_snapshot_count_bounds(sandboxes: u64, rows: i64, charts: i64) {
    let actual = snapshot_count_bounds(sandboxes, rows, charts);
    assert(actual matches Ok((r, c)) ==> r as int == rows as int + 1 && c as int == charts as int + 1); // checks snapshot_count_bounds_rule as report_snapshot_counts with check_snapshot_count_bounds in report_snapshot::report_snapshot_requires_exact_retained_authority
    let extra = snapshot_count_bounds(1, 1, 4);
    let short = snapshot_count_bounds(1, 1, 2);
    let overflow = snapshot_count_bounds(1, 1, i64::MAX);
    assert(extra == Ok((2, 5)));
    assert(short is Err && short->Err_0 is Unavailable);
    assert(overflow is Err && overflow->Err_0 is Unavailable);
}

fn check_projection_head(generation: i64) {
    let exact = projection_head(Some(Some(generation)), Some(generation), true, false);
    assert(exact == Ok(Some(generation))); // checks projection_head_rule as report_snapshot_projection_head with check_projection_head in report_snapshot::report_snapshot_requires_exact_retained_authority
    let absent = projection_head(None, None, false, true);
    let wrong = projection_head(Some(Some(3)), Some(4), true, false);
    let invalidated = projection_head(Some(Some(3)), Some(3), true, true);
    assert(absent == Ok(None));
    assert(wrong is Err && wrong->Err_0 is Unavailable);
    assert(invalidated is Err && invalidated->Err_0 is Unavailable);
}

fn check_initial_namespace() {
    let descriptor = view_descriptor();
    let job = ReadyJob {
        state: ReadyState::ViewReady, lease_until: Some(0), generation: Some(3),
        logical_expires_at: Some(23), retain_until: Some(Some(23)),
    };
    let absent = initial_namespace(SnapshotKind::Retained, &job, &descriptor, RetirementDeadline::Absent);
    assert(!absent);
    let present = initial_namespace(SnapshotKind::Retained, &job, &descriptor, RetirementDeadline::At(21));
    assert(present); // checks initial_namespace_rule as report_snapshot_initial_namespace with check_initial_namespace in report_snapshot::report_snapshot_requires_exact_retained_authority
}

fn check_snapshot_recheck() {
    let before = SnapshotVersion { generation: Some(1), rows: Some(1), charts: Some(3) };
    let changed = SnapshotVersion { generation: Some(1), rows: Some(1), charts: Some(4) };
    let unchanged = snapshot_recheck(&before, &before);
    let different = snapshot_recheck(&before, &changed);
    assert(unchanged && !different); // checks snapshot_recheck_rule as report_snapshot_recheck with check_snapshot_recheck in report_snapshot::report_snapshot_requires_exact_retained_authority
}

fn check_snapshot_generation_matches(before: i64) {
    let changed = snapshot_generation_matches(Some(before), Some(8));
    assert(changed <==> before == 8); // checks snapshot_generation_matches_rule as report_snapshot_generation_matches with check_snapshot_generation_matches in report_snapshot::report_snapshot_requires_exact_retained_authority
    let exact = snapshot_generation_matches(Some(7), Some(7));
    let absent = snapshot_generation_matches(Some(7), None);
    assert(exact && !absent);
}


fn check_initial_clock(expires: u64, sample: u64) {
    let second = initial_clock(expires, Some(sample), RetirementDeadline::At(30));
    assert(second == (sample < expires)); // checks initial_clock_rule as report_snapshot_clock with check_initial_clock in report_snapshot::report_snapshot_preserves_lifetime_precedence
    let first = initial_clock(20, None, RetirementDeadline::Absent);
    let malformed = initial_clock(20, None, RetirementDeadline::Invalid);
    assert(first && !malformed);
}

fn check_snapshot_count_matches(expected: i64, actual: u64) {
    let matches = snapshot_count_matches(expected, actual);
    assert(matches == (expected as u64 == actual)); // checks snapshot_count_matches_rule as report_snapshot_count_match with check_snapshot_count_matches in report_snapshot::report_snapshot_requires_exact_retained_authority
    let exact = snapshot_count_matches(7, 7);
    let surplus = snapshot_count_matches(7, 8);
    assert(exact && !surplus);
}

fn check_snapshot_family(family: String) {
    let mut families = Vec::new();
    families.push(family);
    let requested = families[0].as_str();
    let included = snapshot_family(families.as_slice(), requested);
    assert(included); // checks snapshot_family_rule as report_snapshot_family with check_snapshot_family in report_snapshot::report_snapshot_requires_exact_retained_authority
    let empty: Vec<String> = Vec::new();
    let absent = snapshot_family(empty.as_slice(), requested);
    assert(!absent);
}

fn check_snapshot_key(id: &str, principal: &str) {
    let ordinary = snapshot_key(id, principal, false);
    assert(ordinary.report@ == id@ && ordinary.principal@ == principal@ && !ordinary.admin); // checks snapshot_key_rule as report_snapshot_key with check_snapshot_key in report_snapshot::report_snapshot_requires_exact_retained_authority
    let admin = snapshot_key(id, principal, true);
    assert(admin.admin);
}

fn check_snapshot_available() {
    let available = snapshot_available(false);
    let invalidated = snapshot_available(true);
    assert(available is Ok && invalidated matches Err(SnapshotError::Unavailable)); // checks snapshot_available_rule as report_snapshot_available with check_snapshot_available in report_snapshot::report_snapshot_requires_exact_retained_authority
}

fn check_projection_membership() {
    let ordinary = projection_membership_required(SnapshotKind::Ordinary);
    let retained = projection_membership_required(SnapshotKind::Retained);
    let foreign = projection_membership_required(SnapshotKind::Foreign);
    assert(ordinary && !retained && !foreign); // checks projection_membership_rule as report_snapshot_projection_membership with check_projection_membership in report_snapshot::report_snapshot_requires_exact_retained_authority
}
}
