use cma_sandbox_contract::runtime_request_audit::{
    check_optional_workspace_audit_id, optional_workspace_audit_id,
};
use cma_sandbox_contract::sandbox_metrics::{
    bounded_metrics_selection, exact_label_value, raw_series_label_value, raw_series_name_matches,
    raw_series_samples_match, raw_series_stored_name, raw_series_stored_samples,
    valid_metric_label, valid_metric_label_prefix, valid_selection, RawPhysicalSeries, RawSample,
};
use vstd::utf8::encode_utf8;

verus! {

pub fn check_optional_workspace_identifier(input: Option<&str>) {
    let actual = check_optional_workspace_audit_id(input);
    let ghost supplied = match input {
        Some(text) => if text@.len() > 0 { Some(text@) } else { None },
        None => None,
    };
    let ghost emitted = match actual {
        Some(text) => Some(text@),
        None => None,
    };
    assert(emitted == supplied); // checks optional_workspace_audit_id with check_optional_workspace_identifier in boundary::wire_port::workspace_audit_matrix::workspace_removal_attempt_retains_only_nonempty_optional_ids
}

proof fn optional_workspace_identifier_literals() {
    reveal_strlit("");
    reveal_strlit(" ");
    assert(""@ =~= Seq::<char>::empty());
    assert(" "@ =~= seq![' ']);
    assert(optional_workspace_audit_id(None, None));
    assert(optional_workspace_audit_id(Some(""), None));
    assert(!optional_workspace_audit_id(Some(""), Some("")));
    assert(optional_workspace_audit_id(Some(" "), Some(" ")));
    assert(!optional_workspace_audit_id(Some(" "), None));
    assert(!optional_workspace_audit_id(Some(" "), Some("")));
}

pub fn check_raw_series_name(series: &RawPhysicalSeries) {
    let name = series.name();
    assert(name@ == raw_series_stored_name(series)); // checks raw_series_name_matches with check_raw_series_name in boundary::raw_series_access::raw_series_borrows_the_name_and_all_sample_values_in_order
}

pub fn check_raw_series_samples(series: &RawPhysicalSeries) {
    let samples = series.samples();
    assert(samples@ == raw_series_stored_samples(series)); // checks raw_series_samples_match with check_raw_series_samples in boundary::raw_series_access::raw_series_borrows_the_name_and_all_sample_values_in_order
}

proof fn raw_series_projection_literals(sample: RawSample) {
    let name = seq!['x', '-', 'y'];
    assert(raw_series_name_matches(name, name));
    assert(name.len() == 3 && Seq::<char>::empty().len() == 0);
    assert(!raw_series_name_matches(name, Seq::<char>::empty()));
    assert(name[0] == 'x' && seq!['y', '-', 'x'][0] == 'y');
    assert(!raw_series_name_matches(name, seq!['y', '-', 'x']));
    assert(raw_series_samples_match(seq![], seq![]));
    assert(raw_series_samples_match(seq![sample], seq![sample]));
    assert(seq![sample].len() == 1 && Seq::<RawSample>::empty().len() == 0);
    assert(!raw_series_samples_match(seq![sample], seq![]));
}

pub fn check_raw_series_label(key: &str, candidate: Option<(&str, &str)>) {
    let label = exact_label_value(key, candidate);
    let ghost expected = match candidate {
        None => None,
        Some((name, value)) => if name@ != key@ { None } else { Some(value@) },
    };
    let ghost received = match label {
        None => None,
        Some(value) => Some(value@),
    };
    assert(received == expected); // checks raw_series_label_value with check_raw_series_label in boundary::raw_series_access::raw_series_labels_preserve_exact_keys_values_and_absence
}

proof fn raw_series_label_literals() {
    reveal_strlit("x");
    reveal_strlit("X");
    reveal_strlit("");
    reveal_strlit(" v ");
    assert("x"@ =~= seq!['x']);
    assert("X"@ =~= seq!['X']);
    assert(""@ =~= Seq::<char>::empty());
    assert(" v "@ =~= seq![' ', 'v', ' ']);
    assert(raw_series_label_value("x", None, None));
    assert(raw_series_label_value("x", Some(("x", "")), Some("")));
    assert(raw_series_label_value("x", Some(("x", " v ")), Some(" v ")));
    assert(!raw_series_label_value("x", Some(("x", " v ")), Some("")));
    assert(raw_series_label_value("x", Some(("X", " v ")), None));
    assert(!raw_series_label_value("x", Some(("X", " v ")), Some(" v ")));
}

spec fn expected_selection_name(name: String) -> bool {
    let spelling = encode_utf8(name@);
    spelling.len() > 0 && spelling.len() < 254
        && valid_metric_label_prefix(spelling, spelling.len() as int)
}

pub fn check_bounded_metrics_selection(
    cluster: &str,
    namespace: &str,
    names: &[String],
    from: u64,
    to: u64,
) {
    let accepted = valid_selection(cluster, namespace, names, from, to);
    let ghost entries = names@;
    let ghost expected = valid_metric_label(cluster, true)
        && valid_metric_label(namespace, true)
        && entries.len() > 0 && entries.len() < 101
        && !(exists|i: int| 0 <= i < entries.len() && !expected_selection_name(#[trigger] entries[i]))
        && from < to && to as int <= from as int + 86_400;
    assert(accepted == expected); // checks bounded_metrics_selection with check_bounded_metrics_selection in boundary::metrics_selection::metrics_selection_checks_each_scope_name_and_time_bound
}

proof fn metrics_selection_literals(scope: &str, valid: String, invalid: String)
    requires
        valid_metric_label(scope, true),
        expected_selection_name(valid),
        !expected_selection_name(invalid),
{
    let one = seq![valid];
    let two = seq![valid, invalid];
    let hundred = Seq::new(100, |_: int| valid);
    let hundred_one = Seq::new(101, |_: int| valid);
    assert forall |i: int| 0 <= i < hundred.len() implies
        expected_selection_name(#[trigger] hundred[i]) by {
        assert(hundred[i] == valid);
    }
    assert(two[1] == invalid);
    assert(bounded_metrics_selection(scope, scope, one, 17, 18, true));
    assert(bounded_metrics_selection(scope, scope, hundred, 17, 86_417, true));
    assert(!bounded_metrics_selection(scope, scope, hundred_one, 17, 86_417, true));
    assert(!bounded_metrics_selection(scope, scope, seq![], 17, 18, true));
    assert(!bounded_metrics_selection(scope, scope, two, 17, 18, true));
    assert(!bounded_metrics_selection(scope, scope, one, 17, 86_418, true));
    assert(!bounded_metrics_selection(scope, scope, one, 17, 17, true));
    assert(!bounded_metrics_selection(scope, scope, one, 17, 16, true));
}

}
