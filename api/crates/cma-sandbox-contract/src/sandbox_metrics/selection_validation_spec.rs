pub use selection_validation::{bounded_metrics_selection, valid_selection, valid_selection_names};

verus! {
pub open spec fn selection_validation_result(selection: &Selection<'_>, result: Result<(), MetricsExportError>) -> bool {
    bounded_metrics_selection(selection.cluster, selection.namespace, selection.names@,
        selection.from, selection.to, result is Ok)
        && (result is Ok || result == Err(MetricsExportError::InvalidSelection))
}
}
