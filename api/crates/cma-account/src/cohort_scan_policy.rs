//! Query bounds for an account cohort's shared collection scan.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("cohort_scan_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ScanContinuation<T> {
    pub expression: &'static str,
    pub comparison: &'static str,
    pub field: &'static str,
    pub literal: &'static str,
    pub after: T,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CohortScanQuery<'a, T> {
    pub collection: &'a str,
    pub continuation: Option<ScanContinuation<T>>,
    pub sort: (&'static str, i32),
    pub hint: &'static str,
    pub limit: i64,
}

/// Scan one page in the server's BSON identity order, after the original cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures cohort_scan_query_rule(collection, after, plan),
))]
#[allow(clippy::manual_map)] // Verus checks the explicit match over the optional cursor.
pub fn cohort_scan_query<T>(collection: &str, after: Option<T>) -> CohortScanQuery<'_, T> {
    let continuation = match after {
        None => None,
        Some(after) => Some(ScanContinuation {
            expression: "$expr",
            comparison: "$gt",
            field: "$_id",
            literal: "$literal",
            after,
        }),
    };
    CohortScanQuery {
        collection,
        continuation,
        sort: ("_id", 1),
        hint: "_id_",
        limit: 500,
    }
}
