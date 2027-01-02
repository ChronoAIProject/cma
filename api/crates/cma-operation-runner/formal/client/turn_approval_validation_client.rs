use cma_operation_runner::fenced_timeout::turn_timeout_validation_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_retained_approval_header(header: &RetainedApprovalHeader) {
    let valid = retained_approval_header_valid(header);
    let ghost width = header.offset_max as int - header.offset_min as int;
    let ghost exact = header.admitted >= 0 && header.observed >= header.admitted
        && 0 < header.episode_limit <= 300_000 && 0 < header.cumulative_limit <= 300_000
        && header.clock_valid_until >= header.admitted && 0 <= width <= 4_000
        && header.operations <= 64;
    assert(valid == exact); // checks retained_approval_header_rule with turn_approval_validation_client::check_retained_approval_header in fenced_timeout::turn_timeout_validation::approval_budget_binds_each_original_row
}

pub fn check_retained_approval_binding(operation: &str, attempt: &str, provider: &str, authority: &str) {
    let valid = retained_approval_binding_valid(operation, attempt, provider, authority);
    let operation_valid = timeout_identifier(operation, 256);
    let attempt_valid = timeout_identifier(attempt, 256);
    let provider_valid = timeout_identifier(provider, 64);
    let digest_valid = timeout_hex(authority, 64);
    assert(valid == (operation_valid && attempt_valid && provider_valid && digest_valid)); // checks retained_approval_binding_rule with turn_approval_validation_client::check_retained_approval_binding in fenced_timeout::turn_timeout_validation::approval_budget_binds_each_original_row
}

pub fn check_retained_approval_row(row: &RetainedApprovalRow<'_>, admitted: i64, observed: i64, earlier: &[&str]) {
    let valid = retained_approval_row_valid(row, admitted, observed, earlier);
    let ghost prior = forall |i: int| 0 <= i < earlier@.len() ==> (#[trigger] earlier@[i]@) != row.operation@;
    let ghost has_start = row.started is Some;
    let ghost shape = has_start == (row.expires is Some) && has_start == (row.review is Some)
        && has_start == (row.receipt is Some) && has_start == (row.revision > 0)
        && (row.resolution is Some) == (row.ended is Some)
        && (row.resolution is None || has_start);
    let ghost times = !(row.started matches Some(start) && (start < row.registered || start > observed))
        && !(row.ended matches Some(end) && (end < 0
            || (row.started matches Some(start) && (end < start || end > observed))))
        && !((row.started, row.expires) matches (Some(start), Some(expires)) && expires < start)
        && !((row.ended, row.expires) matches (Some(end), Some(expires)) && row.resolution matches Some(RetainedApprovalResolution::Approved) && end > expires);
    let review = match row.review { Some(value) => timeout_identifier(value, 256), None => true };
    let receipt = match row.receipt { Some(value) => timeout_hex(value, 64), None => true };
    let ghost exact = admitted <= row.registered <= observed && row.revision <= 9_007_199_254_740_991
        && prior && shape && times && review && receipt;
    assert(valid == exact); // checks retained_approval_row_rule with turn_approval_validation_client::check_retained_approval_row in fenced_timeout::turn_timeout_validation::approval_budget_binds_each_original_row
}

pub fn check_retained_approval_budget(header: &RetainedApprovalHeader, rows: &[RetainedApprovalOperation<'_>]) {
    let valid = retained_approval_budget_valid(header, rows);
    let header_ok = retained_approval_header_valid(header);
    let ghost all_rows = forall |at: int| 0 <= at < rows@.len()
        ==> #[trigger] approval_operation_valid(header, rows@, at);
    assert(valid == (header.operations == rows.len() && header_ok && all_rows)); // checks retained_approval_budget_rule with turn_approval_validation_client::check_retained_approval_budget in fenced_timeout::turn_timeout_validation::approval_budget_binds_each_original_row
}

}
