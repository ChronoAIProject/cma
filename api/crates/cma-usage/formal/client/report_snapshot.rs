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
    proof { reveal_strlit("ready"); reveal_strlit("view_ready"); }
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

fn check_ready_snapshot(expires: i64) {
    let view = ReadyJob {
        state: ReadyState::ViewReady, lease_until: Some(0),
        generation: Some(3), logical_expires_at: Some(23), retain_until: Some(Some(expires)),
    };
    let accepted = ready_job(&view, true, true, 23);
    assert(accepted <==> expires == 23); // checks ready_job_rule as report_snapshot_ready_job with check_ready_snapshot in report_snapshot::report_snapshot_requires_exact_retained_authority
    let wrong_basis = ready_job(&view, true, false, 23);
    assert(!wrong_basis);
    let exact = ReadyJob {
        state: ReadyState::ViewReady, lease_until: Some(0),
        generation: Some(2), logical_expires_at: Some(23), retain_until: Some(Some(23)),
    };
    let accepted = ready_job(&exact, true, true, 23);
    assert(accepted);
}

fn check_retained_namespace() {
    let ordinary = ReadyJob {
        state: ReadyState::Ready, lease_until: Some(8),
        generation: None, logical_expires_at: None, retain_until: None,
    };
    let actual = retained_namespace(SnapshotKind::Ordinary, &ordinary, false);
    assert(actual is Ok && actual->Ok_0 is Ordinary); // checks retained_namespace_rule as report_snapshot_retained_namespace with check_retained_namespace in report_snapshot::report_snapshot_requires_exact_retained_authority
    let malformed_view = retained_namespace(SnapshotKind::Retained, &ordinary, false);
    let foreign = retained_namespace(SnapshotKind::Foreign, &ordinary, true);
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
    let absent = initial_namespace(SnapshotKind::Retained, true, RetirementDeadline::Absent);
    assert(!absent);
    let present = initial_namespace(SnapshotKind::Retained, true, RetirementDeadline::At(21));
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

}
