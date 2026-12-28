verus! {

pub open spec fn export_window_rule(
    length: usize, from: u64, to: u64, result: Option<(u64, u64)>,
) -> bool {
    let lower = from as int * 1_000;
    let upper = to as int * 1_000;
    if length <= 33_554_432 && lower <= u64::MAX as int && upper <= u64::MAX as int {
        match result {
            Some((lo, hi)) => lo as int == lower && hi as int == upper,
            None => false,
        }
    } else {
        result is None
    }
}

pub open spec fn export_label_matches(observed: Option<&str>, expected: Seq<char>) -> bool {
    match observed {
        Some(label) => label@ == expected,
        None => false,
    }
}

pub open spec fn export_row_rule<'a>(
    scope: &ExportScope<'_>, name: Option<&'a String>, row: RowFields<'_>, result: Option<&'a String>,
) -> bool {
    let fields_match = {
        &&& export_label_matches(row.metric_name, scope.metric_name@)
        &&& export_label_matches(row.cluster, scope.cluster@)
        &&& export_label_matches(row.namespace, scope.namespace@)
        &&& export_label_matches(row.job, "kubelet"@)
        &&& export_label_matches(row.metrics_path, scope.metrics_path@)
        &&& (scope.is_volume || export_label_matches(row.container, "runtime"@))
        &&& row.value_count == row.timestamp_count
        &&& row.value_count <= 300_000
    };
    result == match name {
        Some(value) if fields_match && export_selected_identity(scope.names@, value@) => Some(value),
        _ => None,
    }
}

pub open spec fn export_selected_identity(names: Seq<String>, name: Seq<char>) -> bool {
    exists |i: int| 0 <= i < names.len() && (#[trigger] names[i])@ == name
}

}
