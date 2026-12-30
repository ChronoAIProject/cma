use cma_gateway::binding_diagnostic_rules::*;
use vstd::prelude::*;
use vstd::string::{is_ascii, is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {

pub fn check_diagnostic_sample(observed: u64, now_ms: u64, holds: usize, maximum: usize) {
    let result = sample_allowed(observed, now_ms, holds, maximum);
    let exact = sample_allowed(7, 12_999, 64, 64);
    let stale = sample_allowed(7, 13_000, 64, 64);
    let future = sample_allowed(13, 12_999, 1, 64);
    let too_many = sample_allowed(7, 12_999, 65, 64);
    assert(result == (observed as int <= (now_ms as int) / 1000 <= observed as int + 5 && holds <= maximum) && exact && !stale && !future && !too_many); // checks diagnostic_sample_rule with diagnostics_cases::check_diagnostic_sample in binding_diagnostics::diagnostic_sample_checks_age_count_and_exact_phase
}

pub fn check_diagnostic_hold(observed: u64, retry: Option<u64>) {
    let current = hold_allowed(true, 1, observed, observed, retry, true);
    let deferred = hold_allowed(true, 1, 14, 15, Some(316), true);
    let too_far = hold_allowed(true, 1, 14, 15, Some(317), true);
    let retrying = hold_allowed(true, 1, 15, 15, None, false);
    let wrong_phase = hold_allowed(true, 1, 15, 15, Some(15), false);
    let no_retry = hold_allowed(true, 1, 15, 15, None, true);
    let duplicate = hold_allowed(false, 1, 15, 15, None, false);
    let ghost deadline_valid = match retry {
        Some(time) => time as int <= observed as int + 301,
        None => false,
    };
    assert(current == deadline_valid && deferred && !too_far && retrying && !wrong_phase && !no_retry && !duplicate); // checks diagnostic_hold_rule with diagnostics_cases::check_diagnostic_hold in binding_diagnostics::diagnostic_sample_checks_age_count_and_exact_phase
}

pub fn check_diagnostic_report_budget(bytes: usize) {
    let full = reserve_hold_bytes(Some(bytes), bytes);
    let empty = reserve_hold_bytes(None, 0);
    let exact = reserve_hold_bytes(Some(10), 9);
    let spare = reserve_hold_bytes(Some(10), 7);
    assert(full is None && empty is None && exact == Some(0usize) && spare == Some(2usize)); // checks diagnostic_report_budget_rule with diagnostics_cases::check_diagnostic_report_budget in binding_diagnostics::diagnostic_reports_retain_one_ordered_prefix
}

pub fn check_diagnostic_text(text: &str, maximum: usize) {
    let actual = valid_text(text, maximum);
    let exact = valid_text("id ", 3);
    let oversized = valid_text("id ", 2);
    let control = valid_text("id\u{0085}", 4);
    let empty = valid_text("", 4);
    proof {
        reveal_strlit("id ");
        reveal_strlit("id\u{0085}");
        reveal_strlit("");
        assert(is_ascii("id "));
        assert(is_ascii(""));
        is_ascii_spec_bytes("id ");
        is_ascii_spec_bytes("");
        assert("id ".spec_bytes().len() == 3);
        assert("".spec_bytes().len() == 0);
        assert("id\u{0085}"@[2] == '\u{0085}');
        assert(exists |i: int| 0 <= i < "id\u{0085}"@.len() && 127 <= ((#[trigger] "id\u{0085}"@[i]) as u32) < 160);
    }
    let ghost clean = forall |index: int| 0 <= index < text@.len() ==> {
        let value = (#[trigger] text@[index]) as u32;
        value >= 32 && (value < 127 || value >= 160)
    };
    assert(actual == (1 <= text.spec_bytes().len() <= maximum && clean) && exact && !oversized && !control && !empty); // checks diagnostic_text_rule with diagnostics_cases::check_diagnostic_text in binding_diagnostics::diagnostic_sample_checks_age_count_and_exact_phase
}

pub fn check_diagnostic_report_capacity(reporters: usize) {
    let possible = report_capacity(reporters, 262144);
    let exact = report_capacity(3, 1792);
    let insufficient = report_capacity(3, 1791);
    let overflow = report_capacity(usize::MAX, 262144);
    let ghost accounted = match possible {
        Some(remaining) => remaining as int + 256 * reporters as int == 261120,
        None => 256 * reporters as int > 261120,
    };
    assert(accounted && exact == Some(0usize) && insufficient is None && overflow is None); // checks diagnostic_report_capacity_rule with diagnostics_cases::check_diagnostic_report_capacity in binding_diagnostics::diagnostic_reports_retain_one_ordered_prefix
}

}
