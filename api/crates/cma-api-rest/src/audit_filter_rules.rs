//! Bind Activity continuation cursors to the original non-pagination request.

use cma_types::{ActivityQuery, DEFAULT_ACTIVITY_LIMIT};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("audit_filter_rules_spec.rs");

/// The filter fingerprint is independent of page position and page size.
/// Every identity, time and disclosure filter remains exactly as supplied.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_filter_query_rule(query,result)))]
pub fn audit_filter_query(query: ActivityQuery) -> ActivityQuery {
    ActivityQuery {
        actor: query.actor,
        action: query.action,
        result: query.result,
        channel: query.channel,
        recorded_from: query.recorded_from,
        recorded_before: query.recorded_before,
        exclude_successful_reads: query.exclude_successful_reads,
        requests_only: query.requests_only,
        limit: DEFAULT_ACTIVITY_LIMIT,
        cursor: None,
    }
}
