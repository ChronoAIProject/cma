verus! {

pub open spec fn metrics_error_category_rule(error: MetricsExportError, category: ContextCategory) -> bool {
    if error is InvalidSelection {
        category == ContextCategory::Rejected
    } else {
        category == ContextCategory::Unavailable
    }
}

}
