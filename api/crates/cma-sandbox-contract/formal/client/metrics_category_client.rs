use cma_sandbox_contract::error::{metrics_category::{metrics_error_category, metrics_error_diagnostic}, ContextCategory};
use cma_sandbox_contract::sandbox_metrics::MetricsExportError;
use vstd::prelude::*;

verus! {

pub fn check_metrics_error_category() {
    let selection = metrics_error_category(MetricsExportError::InvalidSelection);
    assert(selection == ContextCategory::Rejected); // checks metrics_error_category_rule with metrics_category_client::check_metrics_error_category in boundary::errors::metrics_adapter_errors_keep_the_category_and_diagnostic
    let response = metrics_error_category(MetricsExportError::InvalidResponse);
    assert(response == ContextCategory::Unavailable);
}

pub fn check_metrics_error_diagnostic() {
    let selection = metrics_error_diagnostic(MetricsExportError::InvalidSelection);
    assert(selection@ == "invalid bounded monitoring selection"@); // checks metrics_error_diagnostic_rule with metrics_category_client::check_metrics_error_diagnostic in boundary::errors::metrics_adapter_errors_keep_the_category_and_diagnostic
    let response = metrics_error_diagnostic(MetricsExportError::InvalidResponse);
    assert(response@ == "monitoring response is incomplete, ambiguous or invalid"@);
}

}
