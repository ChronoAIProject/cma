//! Integrity rules for retained Agent Channel usage.
use cma_kit_mongo::integer::signed_value;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("channel_usage_spec.rs");

// Rule — A retained state represents at least one event and fits its BSON long.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_usage_revision_rule(revision, result)))]
pub fn state_revision(revision: u64) -> Option<i64> {
    if revision == 0 {
        None
    } else {
        signed_value(revision)
    }
}

// Rule — The state and latest event are present together or both absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_usage_pair_rule(state, latest, result)))]
pub fn retained_usage_pair<S, E>(
    state: Option<S>,
    latest: Option<E>,
) -> Result<Option<(S, E)>, &'static str> {
    match (state, latest) {
        (Some(state), Some(latest)) => Ok(Some((state, latest))),
        (None, None) => Ok(None),
        _ => Err("channel usage document or index is inconsistent"),
    }
}

// Rule — The BSON schema version, revision and optional active tag all match.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_usage_index_rule(schema, expected_schema, revision, expected_revision, active, expected_active, result)))]
pub fn channel_index_fields_match(
    schema: Option<i64>,
    expected_schema: i64,
    revision: Option<i64>,
    expected_revision: i64,
    active: Option<bool>,
    expected_active: Option<bool>,
) -> bool {
    schema == Some(expected_schema)
        && revision == Some(expected_revision)
        && active == expected_active
}

// Rule — A recorded introduced binding has the exact string, and absence is required otherwise.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_usage_binding_index_rule(observed, expected, result)))]
pub fn binding_index_matches(observed: Option<Option<&str>>, expected: Option<&str>) -> bool {
    match observed {
        Some(Some(id)) => super::audit::field_matches(Some(id), expected),
        Some(None) => false,
        None => expected.is_none(),
    }
}

// Rule — A nonzero cursor has a predecessor and each page reads one lookahead row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_usage_window_rule(cursor, limit, result)))]
pub fn history_window(cursor: i64, limit: u16) -> (Option<i64>, i64) {
    let preceding = if cursor == 0 { None } else { Some(cursor) };
    (preceding, limit as i64 + 1)
}
