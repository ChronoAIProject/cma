use cma_gateway::channel_usage::*;
use vstd::prelude::*;

verus! {

pub fn check_channel_usage_revision(revision: u64) {
    let actual = state_revision(revision);
    let zero = state_revision(0);
    let one = state_revision(1);
    let max = state_revision(i64::MAX as u64);
    let overflow = state_revision(i64::MAX as u64 + 1);
    assert((match actual {
        Some(value) => value > 0 && value as int == revision as int,
        None => revision == 0 || revision > i64::MAX as u64,
    }) && zero is None && one == Some(1_i64) && max == Some(i64::MAX) && overflow is None); // checks channel_usage_revision_rule with channel_usage_cases::check_channel_usage_revision in channel_usage_records::channel_usage_state_requires_a_positive_bson_long
}

pub fn check_channel_usage_pair(state: Option<u64>, latest: Option<bool>) {
    let actual = retained_usage_pair(state, latest);
    let both = retained_usage_pair(Some(7_u64), Some(false));
    let nothing = retained_usage_pair(None::<u64>, None::<bool>);
    let missing = retained_usage_pair(Some(7_u64), None::<bool>);
    let wrong = retained_usage_pair(None::<u64>, Some(false));
    let ghost exact = match actual {
        Ok(Some((value, event))) => state == Some(value) && latest == Some(event),
        Ok(None) => state is None && latest is None,
        Err(text) => text@ == "channel usage document or index is inconsistent"@
            && ((state is None) != (latest is None)),
    };
    assert(exact && both == Ok(Some((7_u64, false))) && nothing == Ok(None)
        && (match missing {
            Err(text) => text@ == "channel usage document or index is inconsistent"@,
            _ => false,
        }) && wrong is Err); // checks channel_usage_pair_rule with channel_usage_cases::check_channel_usage_pair in channel_usage_records::channel_usage_readback_requires_both_records_and_the_requested_agent
}

pub fn check_channel_usage_typed_index(
    schema: Option<i64>, expected_schema: i64,
    revision: Option<i64>, expected_revision: i64,
    active: Option<bool>, expected_active: Option<bool>,
) {
    let actual = channel_index_fields_match(schema, expected_schema, revision, expected_revision, active, expected_active);
    let correct = channel_index_fields_match(Some(1), 1, Some(2), 2, Some(true), Some(true));
    let wrong_version = channel_index_fields_match(Some(2), 1, Some(2), 2, Some(true), Some(true));
    let wrong_revision = channel_index_fields_match(Some(1), 1, Some(1), 2, Some(true), Some(true));
    let wrong_active = channel_index_fields_match(Some(1), 1, Some(2), 2, None, Some(true));
    let ghost exact = schema == Some(expected_schema)
        && revision == Some(expected_revision) && active == expected_active;
    assert(actual == exact && correct && !wrong_version && !wrong_revision && !wrong_active); // checks channel_usage_index_rule with channel_usage_cases::check_channel_usage_typed_index in channel_usage_records::channel_usage_state_requires_a_positive_bson_long
}

pub fn check_channel_usage_binding_index(observed: Option<Option<&str>>, expected: Option<&str>) {
    let actual = binding_index_matches(observed, expected);
    let exact = binding_index_matches(Some(Some("binding-one")), Some("binding-one"));
    let changed = binding_index_matches(Some(Some("binding-two")), Some("binding-one"));
    let unexpected = binding_index_matches(Some(Some("binding-one")), None);
    let absent = binding_index_matches(None, None);
    let malformed = binding_index_matches(Some(None), None);
    let ghost same = match observed {
        Some(Some(value)) => match expected {
            Some(expected) => value@ == expected@,
            None => false,
        },
        None => expected is None,
        Some(None) => false,
    };
    assert(actual == same && exact && !changed && !unexpected && absent && !malformed); // checks channel_usage_binding_index_rule with channel_usage_cases::check_channel_usage_binding_index in channel_usage_records::channel_usage_event_index_requires_exact_typed_fields
}

pub fn check_channel_usage_window(cursor: i64, limit: u16) {
    let (prior, count) = history_window(cursor, limit);
    let initial = history_window(0, 1);
    let next = history_window(7, 10);
    let maximum = history_window(i64::MAX, u16::MAX);
    assert(prior == (if cursor == 0 { None } else { Some(cursor) }) && count as int == (limit as int + 1)
        && initial == (None, 2_i64) && next == (Some(7_i64), 11_i64) && maximum == (Some(i64::MAX), 65_536_i64)); // checks channel_usage_window_rule with channel_usage_cases::check_channel_usage_window in channel_usage_records::channel_usage_history_page_pins_predecessor_and_lookahead
}

pub fn check_channel_usage_event_index(revision: u64, binding: EventBinding<'_>) {
    let actual = event_index("op", "agent", 5, revision, binding);
    let attached = event_index("add", "agent", 5, 7, EventBinding::Attach("binding"));
    let replaced = event_index("replace", "agent", 9, 8, EventBinding::Replace("new"));
    let detached = event_index("remove", "agent", 5, 7, EventBinding::Detach);
    let used = event_index("use", "agent", 5, 7, EventBinding::Use);
    let overflow = event_index("too-large", "agent", 5, i64::MAX as u64 + 1, EventBinding::Use);
    let ghost introduced = match binding {
        EventBinding::Attach(id) | EventBinding::Replace(id) => Some(id@),
        _ => None,
    };
    let ghost exact = match actual {
        None => revision > i64::MAX as u64,
        Some(index) => index.id@ == "op"@ && index.agent@ == "agent"@ && index.schema == 5
            && index.revision as int == revision as int
            && (match index.introduced_binding { Some(id) => Some(id@), None => None }) == introduced,
    };
    assert(exact && overflow is None
        && (attached matches Some(row) && row.id@ == "add"@ && row.revision == 7
            && (row.introduced_binding matches Some(id) && id@ == "binding"@))
        && (replaced matches Some(row) && row.schema == 9 && row.revision == 8
            && (row.introduced_binding matches Some(id) && id@ == "new"@))
        && (detached matches Some(row) && row.introduced_binding is None)
        && (used matches Some(row) && row.introduced_binding is None)); // checks channel_usage_event_index_rule with channel_usage_cases::check_channel_usage_event_index in channel_usage_records::channel_usage_event_index_requires_exact_typed_fields
}

}
