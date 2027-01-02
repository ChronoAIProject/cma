//! Read only the certified order of an existing log carrier index.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("log_keyset_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogOrder {
    pub prefix: &'static str,
    pub direction: i32,
    pub fields: &'static [&'static str],
    pub needs_unique_index: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures log_order_rule(collection, result)))]
pub fn log_order(collection: &str) -> Option<LogOrder> {
    let (fields, needs_unique_index): (&'static [&'static str], bool) =
        if collection == "agent_log_segments" {
            (&["incarnation", "ordinal"], true)
        } else if collection == "agent_log_publications" || collection == "agent_log_admissions" {
            (&["incarnation", "publication_key"], true)
        } else if collection == "agent_log_evidence" {
            (&["incarnation", "evidence_generation", "_id"], false)
        } else if collection == "agent_log_audits" {
            (&["audit_id"], true)
        } else if collection == "agent_capacity_recovery_work" {
            (&["format_version", "_id"], false)
        } else {
            return None;
        };
    Some(LogOrder {
        prefix: "agent_id",
        direction: 1,
        fields,
        needs_unique_index,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LogIndex<'a> {
    pub keys: Vec<(&'a str, Option<i32>)>,
    pub options: Option<LogIndexOptions>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LogIndexOptions {
    pub sparse: Option<bool>,
    pub hidden: Option<bool>,
    pub partial_filter_present: bool,
    pub unique: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures log_index_matches_rule(order, index, result)))]
pub fn log_index_matches(order: LogOrder, index: &LogIndex<'_>) -> bool {
    let Some(options) = index.options else {
        return false;
    };
    if options.sparse == Some(true)
        || options.hidden == Some(true)
        || options.partial_filter_present
        || (order.needs_unique_index && options.unique != Some(true))
    {
        return false;
    }
    if index.keys.is_empty()
        || index.keys.len() - 1 != order.fields.len()
        || index.keys[0].0 != order.prefix
        || index.keys[0].1 != Some(order.direction)
    {
        return false;
    }
    let mut field = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            field <= order.fields.len(),
            index.keys@.len() == order.fields@.len() + 1,
            log_index_prefix_matches(order, index),
            log_index_options_match(order, index.options),
            forall |i: int| 0 <= i < field ==> log_index_field_matches(order, index, i),
        decreases order.fields.len() - field,
    ))]
    while field < order.fields.len() {
        let (name, direction) = index.keys[field + 1];
        if name != order.fields[field] || direction != Some(order.direction) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!log_index_field_matches(order, index, field as int));
            }
            return false;
        }
        field += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures installed_log_order_rule(order, indexes@, result),
))]
pub fn installed_log_order(order: LogOrder, indexes: &[LogIndex<'_>]) -> Option<LogOrder> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= indexes.len(),
            forall |i: int| 0 <= i < index ==> log_index_matches_rule(order, &indexes@[i], false),
        decreases indexes.len() - index,
    ))]
    while index < indexes.len() {
        if log_index_matches(order, &indexes[index]) {
            return Some(order);
        }
        index += 1;
    }
    None
}

// MongoDB server src/mongo/base/error_codes.yml assigns NamespaceNotFound code 26.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const NAMESPACE_NOT_FOUND: i32 = 26;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures missing_log_namespace_rule(command_code, result)))]
pub fn missing_log_namespace(command_code: Option<i32>) -> bool {
    command_code == Some(NAMESPACE_NOT_FOUND)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures log_key_values_rule(order, values@, result),
))]
pub fn log_key_values<T: Copy>(
    order: LogOrder,
    values: &[Option<T>],
) -> Option<Vec<(&'static str, T)>> {
    if values.len() != order.fields.len() {
        return None;
    }
    let mut result = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= values.len(), values.len() == order.fields.len(),
            result@.len() == index,
            forall |i: int| 0 <= i < index ==>
                (#[trigger] result@[i]).0 == order.fields@[i] && values@[i] == Some(result@[i].1),
        decreases values.len() - index,
    ))]
    while index < values.len() {
        let Some(value) = values[index] else {
            return None;
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost prefix = result@; }
        result.push((order.fields[index], value));
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall |i: int| 0 <= i <= index implies
                (#[trigger] result@[i]).0 == order.fields@[i] && values@[i] == Some(result@[i].1) by {
                if i < index {
                    assert(result@[i] == prefix[i]);
                }
            }
        }
        index += 1;
    }
    Some(result)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LogRange<'a, T> {
    pub equal: &'a [(&'static str, T)],
    pub greater: (&'static str, T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LogContinuation<'a, T> {
    pub alternatives: &'static str,
    pub comparison: &'static str,
    pub ranges: Vec<LogRange<'a, T>>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures log_continuation_rule(position@, result)))]
pub fn log_continuation<'a, T: Copy>(position: &'a [(&'static str, T)]) -> LogContinuation<'a, T> {
    let mut ranges = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= position.len(), ranges@.len() == index,
            forall |i: int| 0 <= i < index ==> log_range_at(position@, ranges@[i], i),
        decreases position.len() - index,
    ))]
    while index < position.len() {
        let (equal, _) = position.split_at(index);
        ranges.push(LogRange {
            equal,
            greater: position[index],
        });
        index += 1;
    }
    LogContinuation {
        alternatives: "$or",
        comparison: "$gt",
        ranges,
    }
}
