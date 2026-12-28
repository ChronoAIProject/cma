use super::SOURCE_JOB;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rendering_spec.rs");

// Rule — Render the source name, scope, endpoint, identity match and resource-only runtime container in provider order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures export_selector_rule(metric, cluster, namespace, path, identity, is_volume, quoted_names, result@)))]
pub fn render_selector(
    metric: &str,
    cluster: &str,
    namespace: &str,
    path: &str,
    identity: &str,
    is_volume: bool,
    quoted_names: &str,
) -> String {
    let mut selector = String::new();
    selector.push_str(metric);
    selector.push_str("{cluster=\"");
    selector.push_str(cluster);
    selector.push_str("\",namespace=\"");
    selector.push_str(namespace);
    selector.push_str("\",job=\"");
    selector.push_str(SOURCE_JOB);
    selector.push_str("\",metrics_path=\"");
    selector.push_str(path);
    selector.push_str("\",");
    selector.push_str(identity);
    selector.push_str("=~");
    selector.push_str(quoted_names);
    if !is_volume {
        selector.push_str(",container=\"runtime\"");
    }
    selector.push('}');
    selector
}

// Rule — Anchor the names as one regular expression in request order, preserving duplicates.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures selector_pattern_rule(names@, result@)))]
pub fn selector_pattern(names: &[String]) -> String {
    let mut pattern = String::new();
    pattern.push_str("^(?:");

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= names.len(),
            pattern@ =~= selector_pattern_prefix(names@, index as nat),
        decreases names.len() - index
    ))]
    while index < names.len() {
        if index != 0 {
            pattern.push('|');
        }
        append_selector_name(&mut pattern, names[index].as_str());
        index += 1;
    }

    pattern.push_str(")$");
    pattern
}

// Rule — Append the name literally, quoting each dot with one regular expression backslash.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures selector_name_rule(old(pattern)@, name@, final(pattern)@)))]
pub fn append_selector_name(pattern: &mut String, name: &str) {
    let mut chars = name.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            selector_name_progress(
                old(pattern)@,
                name@,
                vstd::std_specs::iter::IteratorSpec::remaining(&chars),
                pattern@
            ),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&chars).len()
    ))]
    loop {
        let Some(ch) = chars.next() else {
            return;
        };
        if ch == '.' {
            pattern.push('\\');
        }
        pattern.push(ch);
    }
}
