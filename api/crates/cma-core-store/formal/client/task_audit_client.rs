use cma_core_store::task_audit::rules::*;
use vstd::prelude::*;

verus! {
    fn selection_input(bytes: usize) {
        let final_byte = audit_selection_input(512);
        assert(final_byte);
        let excess = audit_selection_input(513);
        assert(!excess); // checks audit_selection_input_rule with task_audit_client::selection_input in task_audit::configuration_cap_counts_utf8_bytes
        let actual = audit_selection_input(bytes);
        assert(actual == (bytes <= 512));
    }

    fn timestamp(seconds: u64, supplied: &str, rendered: &str) {
        proof! { reveal_strlit("same-local"); reveal_strlit("same-utc"); }
        let mismatch = audit_timestamp(17, "same-local", "same-utc");
        assert(mismatch.is_none()); // checks audit_timestamp_rule with task_audit_client::timestamp in task_audit::parsed_timestamp_requires_an_exact_utc_round_trip
        let exact = audit_timestamp(17, "same-utc", "same-utc");
        assert(exact == Some(17u64));
        let actual = audit_timestamp(seconds, supplied, rendered);
        assert(actual.is_some() ==> actual.unwrap() == seconds && supplied@ == rendered@);
        assert(actual.is_none() ==> supplied@ != rendered@);
    }

    fn bounds(from: u64, to: Option<u64>, overdue: u64, observed: u64) {
        let invalid = audit_bounds(10, Some(10u64), 60, 9);
        assert(invalid == AuditBounds::Invalid); // checks audit_bounds_rule with task_audit_client::bounds in task_audit::cohort_rejects_invalid_ranges_before_observation
        let future = audit_bounds(10, None, 60, 9);
        assert(future == AuditBounds::NotStarted);
        let inclusive = audit_bounds(10, None, 604_800, 10);
        assert(inclusive == (AuditBounds::Read { from: 10, through: 10 }));
        let capped = audit_bounds(10, Some(20u64), 60, 30);
        assert(capped == (AuditBounds::Read { from: 10, through: 20 }));
        let actual = audit_bounds(from, to, overdue, observed);
        assert(match actual {
            AuditBounds::Invalid => (to.is_some() && to.unwrap() <= from) || overdue < 60 || overdue > 604_800,
            AuditBounds::NotStarted => observed < from,
            AuditBounds::Read { from: lower, through } => lower == from && from <= through && through <= observed,
        });
    }

    fn report_class(result: &str) {
        proof! { reveal_strlit("receipt_terminal"); reveal_strlit("verified_terminal"); reveal_strlit("unfinished"); reveal_strlit("invalid_record"); }
        let receipt = audit_report_class("receipt_terminal");
        assert(receipt == AuditReportClass::Terminal); // checks audit_report_class_rule with task_audit_client::report_class in task_audit::only_verified_and_receipt_results_are_terminal
        let verified = audit_report_class("verified_terminal");
        assert(verified == AuditReportClass::Terminal);
        let unfinished = audit_report_class("unfinished");
        assert(unfinished == AuditReportClass::Unfinished);
        let invalid = audit_report_class("invalid_record");
        assert(invalid == AuditReportClass::Exception);
        let actual = audit_report_class(result);
        assert((actual == AuditReportClass::Terminal)
            == (result@ == "verified_terminal"@ || result@ == "receipt_terminal"@));
    }

    fn report_entry(class: AuditReportClass, overdue: bool, age: Option<u64>, oldest: u64) {
        let terminal = audit_report_entry(AuditReportClass::Terminal, false, Some(60u64), 12);
        assert(terminal.oldest_unfinished_age == 12); // checks audit_report_entry_rule with task_audit_client::report_entry in task_audit::report_selects_exceptions_and_ignores_terminal_ages
        assert(!terminal.exception);
        let remained = audit_report_entry(AuditReportClass::Unfinished, true, None, 12);
        assert(remained.exception && remained.oldest_unfinished_age == 12);
        let exceptional = audit_report_entry(AuditReportClass::Exception, false, Some(50u64), 12);
        assert(exceptional.exception && exceptional.oldest_unfinished_age == 50);
        let actual = audit_report_entry(class, overdue, age, oldest);
        assert(actual.exception == (overdue || class == AuditReportClass::Exception));
        assert(actual.oldest_unfinished_age >= oldest);
    }

    fn counter_next(current: u64, increment: bool) {
        let full = audit_counter_next(u64::MAX, true);
        assert(full.is_none()); // checks audit_counter_next_rule with task_audit_client::counter_next in task_audit::report_increments_each_present_bucket_and_preserves_the_counter_limit
        let last = audit_counter_next(u64::MAX - 1, true);
        assert(last == Some(u64::MAX));
        let unchanged = audit_counter_next(u64::MAX, false);
        assert(unchanged == Some(u64::MAX));
        let actual = audit_counter_next(current, increment);
        let total = current as int + if increment { 1int } else { 0int };
        assert(total <= u64::MAX ==> actual.is_some() && actual.unwrap() as int == total);
        assert(total > u64::MAX ==> actual.is_none());
    }

    fn observed_age(admitted: u64, observed: u64) {
        let future = audit_observed_age(11, 10);
        assert(future == 0); // checks audit_observed_age_rule with task_audit_client::observed_age in task_audit::report_age_starts_at_the_admission_clock
        let elapsed = audit_observed_age(10, 17);
        assert(elapsed == 7);
        let actual = audit_observed_age(admitted, observed);
        assert(observed <= admitted ==> actual == 0);
        assert(observed > admitted ==> actual > 0 && actual as int + admitted as int == observed as int);
    }

    fn overdue(result: &str, age: Option<u64>, threshold: u64) {
        proof! { reveal_strlit("unfinished"); reveal_strlit("invalid_record"); reveal_strlit("verified_terminal"); reveal_strlit("receipt_terminal"); }
        let exact = audit_overdue("unfinished", Some(60u64), 60);
        assert(exact); // checks audit_overdue_rule with task_audit_client::overdue in task_audit::only_known_nonterminal_ages_at_the_threshold_are_overdue
        let early = audit_overdue("unfinished", Some(59u64), 60);
        assert(!early);
        let invalid = audit_overdue("invalid_record", Some(60u64), 60);
        assert(invalid);
        let unknown = audit_overdue("unfinished", None, 0);
        assert(!unknown);
        let terminal = audit_overdue("verified_terminal", Some(90u64), 60);
        assert(!terminal);
        let receipt = audit_overdue("receipt_terminal", Some(90u64), 60);
        assert(!receipt);
        let actual = audit_overdue(result, age, threshold);
        let live = result@ != "verified_terminal"@ && result@ != "receipt_terminal"@;
        assert(actual == (live && match age {
            Some(seconds) => seconds >= threshold,
            None => false,
        }));
    }

    fn metrics_incomplete(result: &str, count: u64) {
        proof! { reveal_strlit("invalid_record"); reveal_strlit("unfinished"); reveal_strlit("verified_terminal"); reveal_strlit("receipt_terminal"); }
        let vacant = audit_metrics_incomplete("invalid_record", 0);
        assert(!vacant); // checks audit_metrics_incomplete_rule with task_audit_client::metrics_incomplete in task_audit::only_nonzero_exceptional_classes_mark_metrics_incomplete
        let invalid = audit_metrics_incomplete("invalid_record", 1);
        assert(invalid);
        let accepted = audit_metrics_incomplete("receipt_terminal", 1);
        assert(!accepted);
        let actual = audit_metrics_incomplete(result, count);
        assert(actual ==> count > 0);
        assert(actual ==> result@ != "unfinished"@ && result@ != "verified_terminal"@ && result@ != "receipt_terminal"@);
    }

    fn sample_deadline() {
        let seconds = audit_sample_deadline();
        assert(seconds == 10); // checks audit_sample_deadline_rule with task_audit_client::sample_deadline in task_audit::audit_sampling_keeps_the_ten_second_timeout_budget
    }

    fn completion<T>(observed: Option<Result<T, &'static str>>) {
        let late = audit_sample_outcome::<u64>(None);
        assert(late.outcome@ == "timeout"@); // checks audit_sample_outcome_rule with task_audit_client::completion in task_audit::audit_sampling_keeps_payload_and_maps_the_deadline_to_timeout
        assert(late.result == Err("timeout"));
        let success = audit_sample_outcome(Some(Ok(19u64)));
        assert(success.outcome@ == "success"@ && success.result == Ok(19u64));
        let refused = audit_sample_outcome::<u64>(Some(Err("driver")));
        assert(refused.outcome@ == "driver"@ && refused.result == Err("driver"));
        let actual = audit_sample_outcome(observed);
        assert(observed.is_some() ==> actual.result == observed.unwrap());
        assert(observed.is_none() ==> actual.outcome@ == "timeout"@ && actual.result == Err("timeout"));
    }
}
