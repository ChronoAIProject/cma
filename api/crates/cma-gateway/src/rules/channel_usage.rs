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

/// The change carried by an immutable event. Only introductions add an index entry.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum EventBinding<'a> {
    Attach(&'a str),
    Use,
    Detach,
    Replace(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct EventIndex<'a> {
    pub id: &'a str,
    pub agent: &'a str,
    pub schema: i64,
    pub revision: i64,
    pub introduced_binding: Option<&'a str>,
}

/// Project the event index into a signed BSON long without changing its identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_usage_event_index_rule(id, agent, schema, revision, binding, result)))]
pub fn event_index<'a>(
    id: &'a str,
    agent: &'a str,
    schema: i64,
    revision: u64,
    binding: EventBinding<'a>,
) -> Option<EventIndex<'a>> {
    let revision = signed_value(revision)?;
    let introduced_binding = match binding {
        EventBinding::Attach(id) | EventBinding::Replace(id) => Some(id),
        EventBinding::Use | EventBinding::Detach => None,
    };
    Some(EventIndex {
        id,
        agent,
        schema,
        revision,
        introduced_binding,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StateIndex<'a> {
    pub agent: &'a str,
    pub schema: i64,
    pub revision: i64,
    pub active: bool,
}

/// State storage represents at least one event and records the current active status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_usage_state_index_rule(agent, schema, revision, active, result)))]
pub fn state_index(
    agent: &str,
    schema: i64,
    revision: u64,
    active: bool,
) -> Option<StateIndex<'_>> {
    let revision = state_revision(revision)?;
    Some(StateIndex {
        agent,
        schema,
        revision,
        active,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedUsageRead<'a> {
    pub agent: &'a str,
    pub newest_first: i32,
    pub snapshot: bool,
}

/// Both reads target the same Agent under the caller's snapshot policy.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_usage_read_plan_rule(agent, snapshot, result)))]
pub fn retained_usage_read(agent: &str, snapshot: bool) -> RetainedUsageRead<'_> {
    RetainedUsageRead {
        agent,
        newest_first: -1,
        snapshot,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct HistoryQuery<'a> {
    pub agent: &'a str,
    pub after: i64,
    pub predecessor: Option<i64>,
    pub limit: i64,
    pub oldest_first: i32,
}

/// Read the requested Agent's next revisions and the preceding event for a noninitial page.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_usage_history_query_rule(agent, cursor, limit, result)))]
pub fn history_query(agent: &str, cursor: u64, limit: u16) -> Option<HistoryQuery<'_>> {
    let after = signed_value(cursor)?;
    let (predecessor, limit) = history_window(after, limit);
    Some(HistoryQuery {
        agent,
        after,
        predecessor,
        limit,
        oldest_first: 1,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ChannelCommitRead<'a> {
    pub key: &'static str,
    pub operation: &'a str,
}

// Rule — The immutable event read uses the fixed document key and exact retained operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_commit_read_rule(operation, result)))]
pub fn channel_commit_read(operation: &str) -> ChannelCommitRead<'_> {
    ChannelCommitRead {
        key: "_id",
        operation,
    }
}

// Rule — A readback may include later events and must cover the committed after-state.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_revision_covers_commit_rule(retained, committed, result)))]
pub fn retained_revision_covers_commit(retained: u64, committed: u64) -> bool {
    retained >= committed
}
