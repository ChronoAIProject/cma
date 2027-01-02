verus! {

pub open spec fn log_order_fields(collection: &str) -> Option<(Seq<Seq<char>>, bool)> {
    if collection@ == "agent_log_segments"@ {
        Some((seq!["incarnation"@, "ordinal"@], true))
    } else if collection@ == "agent_log_publications"@ || collection@ == "agent_log_admissions"@ {
        Some((seq!["incarnation"@, "publication_key"@], true))
    } else if collection@ == "agent_log_evidence"@ {
        Some((seq!["incarnation"@, "evidence_generation"@, "_id"@], false))
    } else if collection@ == "agent_log_audits"@ {
        Some((seq!["audit_id"@], true))
    } else if collection@ == "agent_capacity_recovery_work"@ {
        Some((seq!["format_version"@, "_id"@], false))
    } else {
        None
    }
}

pub open spec fn log_order_rule(collection: &str, result: Option<LogOrder>) -> bool {
    match log_order_fields(collection) {
        None => result.is_none(),
        Some((fields, unique)) => {
            result matches Some(order) && order.prefix@ == "agent_id"@ && order.direction == 1
                && order.needs_unique_index == unique
                && order.fields@.len() == fields.len()
                && forall |i: int| 0 <= i < fields.len() ==> (#[trigger] order.fields@[i])@ == fields[i]
        },
    }
}

pub open spec fn log_index_prefix_matches(order: LogOrder, index: &LogIndex<'_>) -> bool {
    index.keys@.len() == order.fields@.len() + 1
        && index.keys@[0].0@ == order.prefix@
        && index.keys@[0].1 == Some(order.direction)
}

pub open spec fn log_index_options_match(order: LogOrder, options: Option<LogIndexOptions>) -> bool {
    options matches Some(options) && options.sparse != Some(true) && options.hidden != Some(true)
        && !options.partial_filter_present && (options.unique == Some(true) || !order.needs_unique_index)
}

pub open spec fn log_index_field_matches(order: LogOrder, index: &LogIndex<'_>, field: int) -> bool {
    index.keys@[field + 1].0@ == order.fields@[field]@
        && index.keys@[field + 1].1 == Some(order.direction)
}

pub open spec fn log_index_matches_rule(order: LogOrder, index: &LogIndex<'_>, result: bool) -> bool {
    let shape = log_index_prefix_matches(order, index)
        && forall |field: int| 0 <= field < order.fields@.len() ==>
            #[trigger] log_index_field_matches(order, index, field);
    let options = log_index_options_match(order, index.options);
    if result {
        shape && options
    } else {
        !shape || !options
    }
}

pub open spec fn installed_log_order_rule(
    order: LogOrder, indexes: Seq<LogIndex<'_>>, result: Option<LogOrder>,
) -> bool {
    let present = exists |i: int| 0 <= i < indexes.len()
        && log_index_matches_rule(order, &#[trigger] indexes[i], true);
    if present { result == Some(order) } else { result.is_none() }
}

pub open spec fn missing_log_namespace_rule(command_code: Option<i32>, result: bool) -> bool {
    result <==> command_code == Some(26)
}

pub open spec fn log_key_values_rule<T>(
    order: LogOrder, values: Seq<Option<T>>, result: Option<Vec<(&'static str, T)>>,
) -> bool {
    match result {
        None => values.len() != order.fields@.len()
            || exists |i: int| 0 <= i < values.len() && (#[trigger] values[i]).is_none(),
        Some(keys) => keys@.len() == order.fields@.len() && keys@.len() == values.len()
            && forall |i: int| 0 <= i < keys@.len() ==>
                (#[trigger] keys@[i]).0 == order.fields@[i] && values[i] == Some(keys@[i].1),
    }
}

pub open spec fn log_range_at<T>(position: Seq<(&'static str, T)>, range: LogRange<'_, T>, index: int) -> bool {
    range.equal@ =~= position.subrange(0, index) && range.greater == position[index]
}

pub open spec fn log_continuation_rule<T>(position: Seq<(&'static str, T)>, result: LogContinuation<'_, T>) -> bool {
    &&& result.alternatives@ == "$or"@ && result.comparison@ == "$gt"@
    &&& result.ranges@.len() == position.len()
    &&& forall |i: int| 0 <= i < position.len() ==>
        log_range_at(position, #[trigger] result.ranges@[i], i)
}

}
