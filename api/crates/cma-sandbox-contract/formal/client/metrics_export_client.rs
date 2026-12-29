use cma_sandbox_contract::sandbox_metrics::export_proof::{
    admission, rendering, reporting, samples,
};
use vstd::prelude::*;

verus! {

pub fn check_selection_validation(selection: &cma_sandbox_contract::sandbox_metrics::Selection<'_>) {
    use cma_sandbox_contract::sandbox_metrics::{bounded_metrics_selection, MetricsExportError};
    let result = selection.validate();
    let ghost accepted_scope = bounded_metrics_selection(selection.cluster, selection.namespace,
        selection.names@, selection.from, selection.to, result is Ok);
    assert(accepted_scope && (result is Ok || result == Err(MetricsExportError::InvalidSelection))); // checks selection_validation_result with metrics_export_client::check_selection_validation in boundary::metrics_selection::metrics_selection_checks_each_scope_name_and_time_bound
}

pub fn check_export_selector() {
    let pod = rendering::render_selector("cpu", "a", "b", "/r", "pod", false, "\"n\"");
    let volume = rendering::render_selector("disk", "a", "b", "/m", "pvc", true, "\"v\"");
    let ghost expected_pod = "cpu{cluster=\"a\",namespace=\"b\",job=\"kubelet\",metrics_path=\"/r\",pod=~\"n\",container=\"runtime\"}"@;
    let ghost expected_volume = "disk{cluster=\"a\",namespace=\"b\",job=\"kubelet\",metrics_path=\"/m\",pvc=~\"v\"}"@;
    proof {
        let scope = "{cluster=\""@ + "a"@ + "\",namespace=\""@ + "b"@;
        let endpoint = "\",job=\"kubelet\",metrics_path=\""@;
        assert("\",job=\"kubelet\",metrics_path=\""@ =~= "\",job=\""@ + "kubelet"@ + "\",metrics_path=\""@) by (compute);
        assert("}"@ =~= seq!['}']) by (compute);
        assert("cpu{cluster=\"a\",namespace=\"b\",job=\"kubelet\",metrics_path=\"/r\",pod=~\"n\",container=\"runtime\"}"@ =~= "cpu"@ + ("{cluster=\""@ + "a"@ + "\",namespace=\""@ + "b"@) + ("\",job=\""@ + "kubelet"@ + "\",metrics_path=\""@ + "/r"@ + "\","@ + "pod"@) + "=~"@ + "\"n\""@ + ",container=\"runtime\""@ + seq!['}']) by (compute);
        assert(expected_pod =~= "cpu"@ + scope + endpoint + "/r"@ + "\","@ + "pod"@ + "=~"@ + "\"n\""@ + ",container=\"runtime\""@ + "}"@);
        assert("disk{cluster=\"a\",namespace=\"b\",job=\"kubelet\",metrics_path=\"/m\",pvc=~\"v\"}"@ =~= "disk"@ + ("{cluster=\""@ + "a"@ + "\",namespace=\""@ + "b"@) + ("\",job=\""@ + "kubelet"@ + "\",metrics_path=\""@ + "/m"@ + "\","@ + "pvc"@) + "=~"@ + "\"v\""@ + seq![] + seq!['}']) by (compute);
        assert(expected_volume =~= "disk"@ + scope + endpoint + "/m"@ + "\","@ + "pvc"@ + "=~"@ + "\"v\""@ + "}"@);
    }
    assert((pod@ =~= expected_pod) && (volume@ =~= expected_volume)); // checks export_selector_rule with metrics_export_client::check_export_selector in boundary::metrics_export_contract::selectors_preserve_all_metric_routes_and_literal_name_order
    proof {
        assert(rendering::export_selector_rule("cpu", "a", "b", "/r", "pod", false, "\"n\"", "cpu{cluster=\"a\",namespace=\"b\",job=\"kubelet\",metrics_path=\"/r\",pod=~\"n\",container=\"runtime\"}"@)) by (compute);
        assert(rendering::export_selector_rule("disk", "a", "b", "/m", "pvc", true, "\"v\"", "disk{cluster=\"a\",namespace=\"b\",job=\"kubelet\",metrics_path=\"/m\",pvc=~\"v\"}"@)) by (compute);
    }
}

pub fn check_selector_pattern() {
    let mut first = String::new();
    first.push_str("z.");
    let mut second = String::new();
    second.push_str("a");
    let mut repeated = String::new();
    repeated.push_str("z.");
    let names = [first, second, repeated];
    let result = rendering::selector_pattern(&names);
    proof {
        reveal_strlit("^(?:");
        reveal_strlit(")$");
        reveal_strlit("^(?:z\\.|a|z\\.)$");
        reveal_strlit("z.");
        reveal_strlit("a");
        reveal_with_fuel(rendering::selector_pattern_prefix, 5);
        reveal_with_fuel(rendering::escaped_selector_prefix, 4);
    }
    assert(result@ =~= "^(?:z\\.|a|z\\.)$"@); // checks selector_pattern_rule with metrics_export_client::check_selector_pattern in boundary::metrics_export_contract::selectors_preserve_all_metric_routes_and_literal_name_order
}

pub fn check_selector_name() {
    let mut result = String::new();
    result.push_str("prefix:");
    rendering::append_selector_name(&mut result, "a..");
    proof {
        reveal_strlit("prefix:");
        reveal_strlit("prefix:a\\.\\.");
        reveal_strlit("a..");
        reveal_with_fuel(rendering::escaped_selector_prefix, 5);
    }
    assert(result@ =~= "prefix:a\\.\\."@); // checks selector_name_rule with metrics_export_client::check_selector_name in boundary::metrics_export_contract::selectors_preserve_all_metric_routes_and_literal_name_order
}

pub fn check_export_window() {
    let exact = admission::export_window(33_554_432, 1, 18_446_744_073_709_551);
    let body_over = admission::export_window(33_554_433, 1, 2);
    let from_over = admission::export_window(0, 18_446_744_073_709_552, 2);
    let to_over = admission::export_window(0, 1, 18_446_744_073_709_552);
    assert(exact == Some((1_000u64, 18_446_744_073_709_551_000u64)) && body_over is None && from_over is None && to_over is None); // checks export_window_rule with metrics_export_client::check_export_window in boundary::metrics_export_contract::body_row_and_millisecond_bounds_are_inclusive
}

pub fn check_export_row() {
    let mut name = String::new();
    name.push_str("sample");
    let names = [name];
    let scope = admission::ExportScope {
        metric_name: "cpu",
        cluster: "a",
        namespace: "b",
        metrics_path: "/resource",
        is_volume: false,
        names: &names,
    };
    let admitted = admission::admit_row(&scope, Some(&names[0]), admission::RowFields {
        metric_name: Some("cpu"),
        cluster: Some("a"),
        namespace: Some("b"),
        job: Some("kubelet"),
        metrics_path: Some("/resource"),
        container: Some("runtime"),
        value_count: 300_000,
        timestamp_count: 300_000,
    });
    let too_many = admission::admit_row(&scope, Some(&names[0]), admission::RowFields {
        metric_name: Some("cpu"),
        cluster: Some("a"),
        namespace: Some("b"),
        job: Some("kubelet"),
        metrics_path: Some("/resource"),
        container: Some("runtime"),
        value_count: 300_001,
        timestamp_count: 300_001,
    });
    assert(admitted == Some(&names[0]) && too_many is None); // checks export_row_rule with metrics_export_client::check_export_row in boundary::metrics_export_contract::body_row_and_millisecond_bounds_are_inclusive
}

pub fn check_export_identity() {
    let mut first = String::new();
    first.push_str("other");
    let mut last = String::new();
    last.push_str("sample");
    let names = [first, last];
    let found = admission::selected_identity(&names, "sample");
    let missing = admission::selected_identity(&names, "sample ");
    assert(found && !missing); // checks export_selected_identity with metrics_export_client::check_export_identity in boundary::metrics_export_contract::all_metric_routes_check_required_labels_and_keep_extra_labels
}

pub fn check_export_reading() {
    let lower = samples::admit_reading(1000, 2000, 1000, Some(0x7fef_ffff_ffff_ffff));
    let upper = samples::admit_reading(1000, 2000, 2000, Some(0x8000_0000_0000_0000));
    let stale = samples::admit_reading(1000, 2000, 2000, None);
    let below = samples::admit_reading(1000, 2000, 999, Some(0));
    let above = samples::admit_reading(1000, 2000, 2001, None);
    let infinity = samples::admit_reading(1000, 2000, 1000, Some(0x7ff0_0000_0000_0000));
    let negative = samples::admit_reading(1000, 2000, 1000, Some(0x8000_0000_0000_0001));
    assert(lower && upper && stale && !below && !above && !infinity && !negative); // checks export_reading_rule with metrics_export_client::check_export_reading in boundary::metrics_export_contract::body_row_and_millisecond_bounds_are_inclusive
}

pub fn check_raw_reading() {
    let signed = samples::raw_reading(Some(0x8000_0000_0000_0000));
    let positive = samples::raw_reading(Some(0));
    let absent = samples::raw_reading(None);
    assert(signed is Err ==> signed->Err_0 == ());
    assert(positive is Err ==> positive->Err_0 == ());
    assert(absent is Err ==> absent->Err_0 == ());
    assert(signed == Ok(0x8000_0000_0000_0000u64) && positive == Ok(0u64) && absent == Err(())); // checks export_raw_reading with metrics_export_client::check_raw_reading in boundary::metrics_export_contract::reports_preserve_first_zero_bits_and_raw_requires_bit_identity_and_presence
    assert(signed is Ok);
    assert(signed->Ok_0 == 0x8000_0000_0000_0000u64);
    assert(positive is Ok);
    assert(positive->Ok_0 == 0u64);
    assert(absent is Err);
    assert(absent->Err_0 == ());
}

pub fn check_export_sample_step() {
    use samples::SampleMode::{Raw, Reporting};

    let first = (1000, Some(0x8000_0000_0000_0000));
    let next = (1000, Some(0));
    let raw = samples::sample_step(Raw, first, next);
    let reporting = samples::sample_step(Reporting, first, next);
    let reversed = samples::sample_step(Reporting, next, first);
    let stale = samples::sample_step(Reporting, (1000, None), (1000, None));
    let mixed = samples::sample_step(Reporting, next, (1000, None));
    let later = samples::sample_step(Raw, next, (1001, None));
    assert(raw is Err ==> raw->Err_0 == ());
    assert(reporting is Err ==> reporting->Err_0 == ());
    assert(reversed is Err ==> reversed->Err_0 == ());
    assert(stale is Err ==> stale->Err_0 == ());
    assert(mixed is Err ==> mixed->Err_0 == ());
    assert(later is Err ==> later->Err_0 == ());
    assert(raw == Err(()) && reporting == Ok(false) && reversed == Ok(false) && stale == Ok(false) && mixed == Err(()) && later == Ok(true)); // checks export_sample_step with metrics_export_client::check_export_sample_step in boundary::metrics_export_contract::reports_preserve_first_zero_bits_and_raw_requires_bit_identity_and_presence
    assert(raw is Err);
    assert(raw->Err_0 == ());
    assert(reporting is Ok && !reporting->Ok_0);
    assert(reversed is Ok && !reversed->Ok_0);
    assert(stale is Ok && !stale->Ok_0);
    assert(mixed is Err);
    assert(mixed->Err_0 == ());
    assert(later is Ok && later->Ok_0);
}

pub fn check_export_compaction() {
    use samples::SampleMode::{Raw, Reporting};

    let first = (1000, Some(0x8000_0000_0000_0000));
    let second = (1000, Some(0));
    let last = (2000, None);
    let mut reports = Vec::new();
    reports.push(first);
    reports.push(second);
    reports.push(last);
    let mut raw = Vec::new();
    raw.push(first);
    raw.push(second);
    raw.push(last);
    let kept = samples::compact_samples(&mut reports, Reporting);
    let conflict = samples::compact_samples(&mut raw, Raw);
    proof {
        reveal_with_fuel(samples::export_run_heads, 5);
    }
    assert(kept == Some(2usize)); // checks export_compaction_rule with metrics_export_client::check_export_compaction in boundary::metrics_export_contract::reports_preserve_first_zero_bits_and_raw_requires_bit_identity_and_presence
    assert(reports@ =~= seq![first, last, last]) by {
        let original = seq![first, second, last];
        reveal_with_fuel(samples::export_run_heads, 5);
        assert(samples::compacted_prefix(original, reports@, 3));
        assert(samples::export_run_heads(original, 3) =~= seq![first, last]);
        assert(reports@.take(2) =~= seq![first, last]);
        assert(reports@.len() == 3);
        assert(reports@[0] == first);
        assert(reports@[1] == last);
        assert(reports@[2] == last);
    };
    assert(conflict is None);
    assert(raw@ =~= seq![first, second, last]) by {
        let original = seq![first, second, last];
        assert forall |read: int| 1 <= read < original.len()
            && samples::export_sample_prefix_agrees(original, Raw, read)
            implies read == 1 by {
            if read == 2 {
                assert(original[0].0 == original[1].0);
                assert(!samples::export_duplicate_values(Raw, original[0].1, original[1].1));
                assert(samples::export_sample_prefix_agrees(original, Raw, 2));
            }
        };
        reveal_with_fuel(samples::export_run_heads, 5);
        assert(samples::compacted_prefix(original, raw@, 1));
        assert(raw@ =~= original) by {
            assert(raw@.len() == 3);
            assert(raw@[0] == first);
            assert(raw@[1] == second);
            assert(raw@[2] == last);
        };
    };
}

pub fn check_export_strict() {
    let clean = reporting::admit_strict(0);
    let ambiguous = reporting::admit_strict(1);
    assert(clean && !ambiguous); // checks export_strict_rule with metrics_export_client::check_export_strict in boundary::metrics_export_contract::ambiguity_is_per_name_and_a_later_invalid_row_still_refuses_all_modes
}

pub fn check_export_name() {
    let clean = reporting::report_name(false, false, true);
    let duplicate = reporting::report_name(false, true, true);
    let conflicted = reporting::report_name(false, false, false);
    let withheld = reporting::report_name(true, false, true);
    assert(clean is Insert && duplicate is Withhold && conflicted is Withhold && withheld is KeepWithheld); // checks export_name_rule with metrics_export_client::check_export_name in boundary::metrics_export_contract::ambiguity_is_per_name_and_a_later_invalid_row_still_refuses_all_modes
}

proof fn metrics_selector_literals() {
    reveal_strlit("a.");
    reveal_with_fuel(rendering::escaped_selector_prefix, 4);
    assert(rendering::selector_name_rule("prefix:"@, "a."@, "prefix:a\\."@)) by (compute);
    assert(!rendering::selector_name_rule("prefix:"@, "a."@, "prefix:a."@)) by (compute);
    assert(rendering::selector_pattern_rule(seq![], "^(?:)$"@)) by (compute);
    assert(!rendering::selector_pattern_rule(seq![], "^(?:)"@)) by (compute);
    assert(rendering::export_selector_rule(
        "m", "a", "b", "/p", "pvc", true, "\"x\"",
        "m{cluster=\"a\",namespace=\"b\",job=\"kubelet\",metrics_path=\"/p\",pvc=~\"x\"}"@,
    )) by (compute);
    assert(!rendering::export_selector_rule(
        "m", "a", "b", "/p", "pvc", false, "\"x\"",
        "m{cluster=\"a\",namespace=\"b\",job=\"kubelet\",metrics_path=\"/p\",pvc=~\"x\"}"@,
    )) by (compute);
}

proof fn metrics_window_literals() {
    let exact = Some((1_000u64, 18_446_744_073_709_551_000u64));
    assert(admission::export_window_rule(33_554_432, 1, 18_446_744_073_709_551, exact));
    assert(!admission::export_window_rule(33_554_432, 1, 18_446_744_073_709_551, None));
    assert(admission::export_window_rule(33_554_433, 1, 2, None));
    assert(!admission::export_window_rule(33_554_433, 1, 2, Some((1_000, 2_000))));
    assert(admission::export_window_rule(0, 1, 18_446_744_073_709_552, None));
    assert(!admission::export_window_rule(0, 1, 18_446_744_073_709_552, exact));
}

proof fn metrics_row_literals(scope: &admission::ExportScope<'_>, name: &String)
    requires
        scope.metric_name@ == "m"@,
        scope.cluster@ == "a"@,
        scope.namespace@ == "b"@,
        scope.metrics_path@ == "/metrics"@,
        scope.is_volume,
        scope.names@.len() == 1,
        scope.names@[0]@ == "x"@,
        name@ == "x"@,
{
    let exact = admission::RowFields {
        metric_name: Some("m"),
        cluster: Some("a"),
        namespace: Some("b"),
        job: Some("kubelet"),
        metrics_path: Some("/metrics"),
        container: None,
        value_count: 300_000,
        timestamp_count: 300_000,
    };
    let over = admission::RowFields {
        metric_name: Some("m"),
        cluster: Some("a"),
        namespace: Some("b"),
        job: Some("kubelet"),
        metrics_path: Some("/metrics"),
        container: None,
        value_count: 300_001,
        timestamp_count: 300_001,
    };
    assert(admission::export_selected_identity(scope.names@, "x"@));
    assert(!admission::export_selected_identity(scope.names@, "x "@));
    assert(admission::export_row_rule(scope, Some(name), exact, Some(name)));
    assert(!admission::export_row_rule(scope, Some(name), over, Some(name)));
}

proof fn metrics_sample_literals() {
    use samples::SampleMode::{Raw, Reporting};
    let positive = (1_000u64, Some(0u64));
    let negative = (1_000u64, Some(0x8000_0000_0000_0000u64));
    let stale = (1_000u64, None);
    let later = (2_000u64, Some(1u64));
    let samples = seq![negative, positive, later];
    let retained = seq![negative, later, later];
    reveal_with_fuel(samples::export_run_heads, 5);
    assert(samples::export_reading_rule(1_000, 2_000, 1_000, Some(0)));
    assert(samples::export_reading_rule(1_000, 2_000, 2_000, Some(0x7fef_ffff_ffff_ffff)));
    assert(!samples::export_reading_rule(1_000, 2_000, 2_001, Some(0)));
    assert(!samples::export_reading_rule(1_000, 2_000, 2_000, Some(0x7ff0_0000_0000_0000)));
    assert(samples::export_raw_reading(Some(1), Ok(1)));
    assert(!samples::export_raw_reading(Some(1), Ok(0)));
    assert(samples::export_raw_reading(None, Err(())));
    assert(!samples::export_raw_reading(None, Ok(0)));
    assert(samples::export_sample_step(Reporting, positive, negative, Ok(false)));
    assert(!samples::export_sample_step(Raw, positive, negative, Ok(false)));
    assert(samples::export_sample_step(Raw, positive, negative, Err(())));
    assert(samples::export_sample_step(Reporting, stale, stale, Ok(false)));
    assert(!samples::export_sample_step(Reporting, stale, positive, Ok(false)));
    assert(samples::export_compaction_rule(samples, Reporting, retained, Some(2)));
    assert(!samples::export_compaction_rule(samples, Reporting, retained, Some(3)));
    assert(samples::export_compaction_rule(samples, Raw, samples, None));
    assert(!samples::export_compaction_rule(samples, Raw, samples, Some(3)));
}

proof fn metrics_reporting_literals() {
    use reporting::NameAction::{Insert, KeepWithheld, Withhold};
    assert(reporting::export_strict_rule(0));
    assert(!reporting::export_strict_rule(1));
    assert(reporting::export_name_rule(false, false, true, Insert));
    assert(!reporting::export_name_rule(false, true, true, Insert));
    assert(reporting::export_name_rule(false, true, true, Withhold));
    assert(reporting::export_name_rule(false, false, false, Withhold));
    assert(!reporting::export_name_rule(true, false, true, Withhold));
    assert(reporting::export_name_rule(true, false, true, KeepWithheld));
}

}
