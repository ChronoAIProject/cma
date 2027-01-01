use crate::snapshot_agent_projection::rules::{projection_revision_rule, projection_text_rule};
verus! {

pub open spec fn summary_full_root_rule(flag: Option<bool>, result: bool) -> bool {
    result <==> flag == Some(true)
}

pub open spec fn summary_shape_rule(shape: SummaryShape, result: bool) -> bool {
    result <==> (
        shape.revision != 0 && shape.has_name && shape.name_bytes <= 64
        && 0 < shape.max_workspaces <= 16 && 0 < shape.max_agents <= 16
        && (shape.status is Failed <==> shape.has_failure)
        && (shape.status is Paused ==> !shape.has_runtime)
        && (shape.status is Retired <==> shape.has_retired_at)
    )
}

pub open spec fn summary_nullable_rule(
    stored: SummaryMirror<'_>, expected: Option<&str>, result: bool,
) -> bool {
    result <==> (
        (expected is None && stored is Null)
        || (expected matches Some(want) && stored matches SummaryMirror::Text(value) && value@ == want@)
    )
}

pub open spec fn summary_pending_rule(pending: Option<bool>, has_lease: bool, result: bool) -> bool {
    result <==> (pending matches Some(current) && (has_lease ==> current))
}

pub open spec fn summary_row_rule(row: SummaryRow<'_>, result: bool) -> bool {
    result <==> {
        &&& summary_shape_rule(row.shape, true)
        &&& row.credential_valid && row.created_at_read
        &&& !(row.shape.status is Rotating) && !row.update_parked
        &&& projection_text_rule(row.expected@, row.observed@, true)
        &&& projection_revision_rule(row.shape.revision, row.stored_revision, true)
        &&& summary_pending_rule(row.pending, row.has_lease, true)
        &&& row.runtime_version_agrees && row.retired_at_agrees && row.lease_expiry_agrees
    }
}

}
