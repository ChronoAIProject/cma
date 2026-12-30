#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Query one extra row only for a positive, bounded audit page.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_query_limit_rule(limit, maximum, result)))]
pub fn audit_query_limit(limit: u16, maximum: u16) -> Option<i64> {
    if limit == 0 || limit > maximum {
        return None;
    }
    Some(i64::from(limit) + 1)
}

// Rule — Decode only audit rows in the caller's schema version.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == audit_schema_rule(observed, expected)))]
pub fn audit_schema_is_current(observed: Option<i64>, expected: i64) -> bool {
    observed == Some(expected)
}

// Rule — Require the BSON envelope to name the exact validated audit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == audit_envelope_rule(row_id, audit_id, row_command, command_id, row_version, version)))]
pub fn audit_envelope_matches(
    row_id: Option<&str>,
    audit_id: &str,
    row_command: Option<&str>,
    command_id: &str,
    row_version: Option<i64>,
    version: i64,
) -> bool {
    let Some(row_id) = row_id else { return false };
    let Some(row_command) = row_command else {
        return false;
    };
    row_id == audit_id && row_command == command_id && row_version == Some(version)
}

// Rule — An audit returned from a query must belong to the requested command.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == audit_command_rule(expected, observed)))]
pub fn audit_command_matches(expected: &str, observed: &str) -> bool {
    expected == observed
}

// Rule — A page with overflow resumes after its last retained row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_boundary_rule(count, limit, result)))]
pub fn audit_page_boundary(count: usize, limit: usize) -> Option<usize> {
    if count <= limit || limit == 0 {
        None
    } else {
        Some(limit - 1)
    }
}
