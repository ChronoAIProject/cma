//! Decisions over the decoded connection identity and resource envelope.

use super::exact_database_scope;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admission_spec.rs");

/// Rule — Effective grants require exactly one authenticated account.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures authenticated_account_rule(count, admitted)))]
pub fn single_authenticated_account(count: usize) -> bool {
    count == 1
}

/// Rule — Preserve the supplied collection for an exact database resource.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    scoped_collection_rule(fields, supplied, database, collection, result)
))]
pub fn scoped_collection<'a>(
    fields: usize,
    supplied: Option<&str>,
    database: &str,
    collection: Option<&'a str>,
) -> Option<&'a str> {
    if exact_database_scope(fields, supplied, database) {
        collection
    } else {
        None
    }
}
