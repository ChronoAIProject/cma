use super::{timeout_hex_shape, timeout_identifier_shape};

verus! {

pub open spec fn retained_approval_header_rule(header: &RetainedApprovalHeader, valid: bool) -> bool {
    valid == (0 <= header.admitted <= header.observed
        && 1 <= header.episode_limit <= 300_000 && 1 <= header.cumulative_limit <= 300_000
        && header.clock_valid_until >= header.admitted
        && 0 <= (header.offset_max as int - header.offset_min as int) <= 4_000
        && header.operations <= 64)
}

pub open spec fn retained_approval_binding_rule(
    operation: &str, attempt: &str, provider: &str, authority: &str, valid: bool,
) -> bool {
    valid == (timeout_identifier_shape(operation, 256) && timeout_identifier_shape(attempt, 256)
        && timeout_identifier_shape(provider, 64) && timeout_hex_shape(authority, 64))
}

pub open spec fn approval_header_of_row(row: &RetainedApprovalRow<'_>, admitted: i64, observed: i64) -> bool {
    admitted <= row.registered <= observed && row.revision <= 9_007_199_254_740_991
}

pub open spec fn prior_approval_ids_differ(id: &str, earlier: Seq<&str>, end: int) -> bool {
    forall |i: int| 0 <= i < end ==> (#[trigger] earlier[i]@) != id@
}

pub open spec fn retained_approval_row_rule(
    row: &RetainedApprovalRow<'_>, admitted: i64, observed: i64, earlier: Seq<&str>, valid: bool,
) -> bool {
    let begun = row.started is Some;
    let resolved = row.resolution is Some;
    let shape = begun == (row.expires is Some) && begun == (row.review is Some)
        && begun == (row.receipt is Some) && (row.ended is Some) == resolved
        && (!resolved || begun) && begun == (row.revision > 0);
    let start = !(row.started matches Some(value) && (value < row.registered || value > observed));
    let end = !(row.ended matches Some(value) && (value < 0
        || (row.started matches Some(started) && (value < started || value > observed))));
    let expiry = !((row.started, row.expires) matches (Some(start), Some(expires)) && start > expires);
    let approval = !((row.ended, row.expires) matches (Some(end), Some(expires)) && row.resolution matches Some(RetainedApprovalResolution::Approved) && end > expires);
    let review_valid = !(row.review matches Some(id) && !timeout_identifier_shape(id, 256));
    let digest_valid = !(row.receipt matches Some(digest) && !timeout_hex_shape(digest, 64));
    valid == (approval_header_of_row(row, admitted, observed)
        && prior_approval_ids_differ(row.operation, earlier, earlier.len() as int)
        && shape && start && end && expiry && approval && review_valid && digest_valid)
}


pub open spec fn prefix_approval_ids<'a>(operations: Seq<RetainedApprovalOperation<'a>>, end: int) -> Seq<&'a str> {
    Seq::new(end as nat, |index: int| operations[index].row.operation)
}

pub open spec fn approval_operation_valid(
    header: &RetainedApprovalHeader, operations: Seq<RetainedApprovalOperation<'_>>, at: int,
) -> bool {
    let operation = operations[at];
    retained_approval_binding_rule(operation.row.operation, operation.attempt, operation.provider, operation.authority, true)
        && retained_approval_row_rule(&operation.row, header.admitted, header.observed,
            prefix_approval_ids(operations, at), true)
}

pub open spec fn approval_prefix_valid(
    header: &RetainedApprovalHeader, operations: Seq<RetainedApprovalOperation<'_>>, end: int,
) -> bool {
    forall |at: int| 0 <= at < end ==> #[trigger] approval_operation_valid(header, operations, at)
}

pub open spec fn retained_approval_budget_rule(
    header: &RetainedApprovalHeader, operations: Seq<RetainedApprovalOperation<'_>>, valid: bool,
) -> bool {
    valid == (header.operations == operations.len() && retained_approval_header_rule(header, true)
        && approval_prefix_valid(header, operations, operations.len() as int))
}

}
