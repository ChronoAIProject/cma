verus! {

pub open spec fn metrics_error_category_rule(error: MetricsExportError, category: ContextCategory) -> bool {
    if error is InvalidSelection {
        category == ContextCategory::Rejected
    } else {
        category == ContextCategory::Unavailable
    }
}

pub open spec fn metrics_error_diagnostic_rule(error: MetricsExportError, message: &'static str) -> bool {
    match error {
        MetricsExportError::InvalidSelection => message@ == "invalid bounded monitoring selection"@,
        MetricsExportError::InvalidResponse => message@ == "monitoring response is incomplete, ambiguous or invalid"@,
    }
}

}
