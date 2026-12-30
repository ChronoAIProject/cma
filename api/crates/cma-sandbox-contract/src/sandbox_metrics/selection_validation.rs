use super::label;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("selection_validation_rules_spec.rs");

// Rule — Validate the two scope labels, every name and the increasing time range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bounded_metrics_selection(cluster, namespace, names@, from, to, result)))]
pub fn valid_selection(
    cluster: &str,
    namespace: &str,
    names: &[String],
    from: u64,
    to: u64,
) -> bool {
    if !label(cluster) || !label(namespace) || names.is_empty() || names.len() > 100 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            super::valid_metric_label(cluster, true),
            super::valid_metric_label(namespace, true),
            1 <= names.len() <= 100,
            index <= names.len(),
            valid_selection_names(names@, index as int),
        decreases names.len() - index
    ))]
    while index < names.len() {
        if !label(names[index].as_str()) {
            return false;
        }
        index += 1;
    }
    from < to && to - from <= 86_400
}
