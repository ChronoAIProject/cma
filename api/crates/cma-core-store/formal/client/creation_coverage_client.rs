use cma_core_store::creation_coverage::rules::*;
use cma_core_store::creation_startup::rules::CoverageHealth;
use vstd::prelude::*;

verus! {

fn stored(first_day: i64, closed_day: i64) -> (row: Certificate)
    ensures row == (Certificate { first_day: Some(first_day), closed_day: Some(closed_day), admissions: Some(0i64), current_version: true }),
{
    Certificate { first_day: Some(first_day), closed_day: Some(closed_day), admissions: Some(0), current_version: true }
}

pub fn check_stored_whole_number() {
    let wide = stored_whole_number(Some(7), None);
    let narrow = stored_whole_number(None, Some(-3));
    let other = stored_whole_number(None, None);
    assert(wide == Some(7i64) && narrow == Some(-3i64) && other is None); // checks stored_whole_number_rule with creation_coverage_client::check_stored_whole_number in creation_coverage::a_stored_number_keeps_its_value_in_either_width
}

pub fn check_coverage_may_start() {
    let next = coverage_may_start(101, 100);
    let today = coverage_may_start(100, 100);
    let later = coverage_may_start(102, 100);
    assert(next && !today && !later); // checks coverage_may_start_rule with creation_coverage_client::check_coverage_may_start in creation_coverage::a_certificate_starts_only_on_the_next_day
}

pub fn check_coverage_start_raced() {
    let raced = coverage_start_raced(true, Some(11000));
    let plain = coverage_start_raced(false, Some(11000));
    let other = coverage_start_raced(true, Some(11600));
    let none = coverage_start_raced(true, None);
    assert(raced && !plain && !other && !none); // checks coverage_start_raced_rule with creation_coverage_client::check_coverage_start_raced in creation_coverage::only_a_contained_duplicate_key_is_read_again
}

pub fn check_coverage_health() {
    let held = coverage_health(true, true, None, 100, None);
    let unread = coverage_health(false, true, None, 100, None);
    let missing = coverage_health(false, true, Some(None), 100, None);
    let fresh = coverage_health(false, true, Some(Some(stored(100, 99))), 100, None);
    let clock = coverage_health(false, true, Some(Some(stored(100, 105))), 100, None);
    let elapsed = coverage_health(false, true, Some(Some(stored(100, 105))), 100, Some(107));
    let early = coverage_health(false, true, Some(Some(stored(100, 105))), 100, Some(106));
    let foreign = coverage_health(false, true, Some(Some(stored(90, 105))), 100, Some(107));
    let loose = coverage_health(false, false, Some(Some(stored(90, 105))), 100, None);
    let ghost settled = held == HealthStep::Known(CoverageHealth::Held) && missing == HealthStep::Known(CoverageHealth::Missing) && fresh == HealthStep::Known(CoverageHealth::Healthy);
    let ghost dated = elapsed == HealthStep::Known(CoverageHealth::Healthy) && early == HealthStep::Known(CoverageHealth::Invalid) && foreign == HealthStep::Known(CoverageHealth::Invalid);
    assert(settled && dated && unread is ReadCertificate && clock is AskClock && loose == HealthStep::Known(CoverageHealth::Healthy)); // checks coverage_health_rule with creation_coverage_client::check_coverage_health in creation_coverage::the_health_equals_the_original_expressions
}

pub fn check_elapsed() {
    let done = elapsed(5, 7);
    let early = elapsed(5, 6);
    let last = elapsed(i64::MAX, i64::MAX);
    assert(done && !early && !last); // checks elapsed_rule with creation_coverage_client::check_elapsed in creation_coverage::a_day_closes_two_days_later
}

pub fn check_confirmed_coverage() {
    let absent = confirmed_coverage(CoverageHealth::Missing);
    let usable = confirmed_coverage(CoverageHealth::Healthy);
    let held = confirmed_coverage(CoverageHealth::Held);
    let damaged = confirmed_coverage(CoverageHealth::Invalid);
    assert(absent is Absent && usable is Usable && held is Held && damaged is HoldFirst); // checks confirmed_coverage_rule with creation_coverage_client::check_confirmed_coverage in creation_coverage::only_a_missing_certificate_may_be_created
}

pub fn check_coverage_writable() {
    let open = coverage_writable(false);
    let held = coverage_writable(true);
    assert(open && !held); // checks coverage_writable_rule with creation_coverage_client::check_coverage_writable in creation_coverage::only_a_missing_certificate_may_be_created
}

pub fn check_admission_window() {
    let window = admission_window(100);
    let ghost open = day_window_holds(window, 90, 99, 100) && day_window_holds(window, 100, 99, 101);
    let ghost shut = day_window_holds(window, 101, 99, 100) || day_window_holds(window, 90, 100, 100) || day_window_holds(window, 90, 98, 99) || day_window_holds(window, 90, 99, 102);
    assert(open && !shut); // checks admission_window_rule with creation_coverage_client::check_admission_window in creation_coverage::a_creation_is_admitted_only_today_or_for_yesterday
}

pub fn check_coverage_lookup(epoch: &str, other: &str)
    requires epoch@ != other@,
{
    let configured = coverage_lookup(false, epoch, epoch);
    let held = coverage_lookup(true, epoch, epoch);
    let retired = coverage_lookup(true, other, epoch);
    assert(configured is Configured && held is Refuse && retired is Retired); // checks coverage_lookup_rule with creation_coverage_client::check_coverage_lookup in creation_coverage::a_held_epoch_still_answers_for_earlier_ones
}

pub fn check_closed_day() {
    let row = stored(100, 105);
    let clock = closed_day(true, 103, row, None);
    let closed = closed_day(true, 103, row, Some(107));
    let young = closed_day(true, 103, row, Some(106));
    let after = closed_day(true, 106, row, Some(108));
    let before = closed_day(false, 99, row, None);
    let plain = closed_day(false, 105, row, None);
    let partial = closed_day(false, 105, Certificate { first_day: Some(100), closed_day: None, admissions: None, current_version: true }, None);
    let ghost open = young is Open && after is Open && before is Open;
    assert(open && clock is AskClock && closed is Closed && plain is Closed && partial is Unreadable); // checks closed_day_rule with creation_coverage_client::check_closed_day in creation_coverage::the_closed_days_equal_the_original_expressions
}

}
