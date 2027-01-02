//! Original profile values and retained reaches in their stable key order.

use cma_types::content_digest::order::sort_entries;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_key_order_spec.rs");

/// Return the last original entry of this key and the start of the next key.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires start < entries.len(),
    ensures latest_key_run_rule(entries, start, result),
))]
pub fn latest_key_run<T>(entries: &[(&str, (usize, T))], start: usize) -> (usize, usize) {
    let first = entries[start].0;
    let mut selected = start;
    let mut next = start + 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start < next <= entries.len(), start <= selected < next,
            first == entries@[start as int].0,
            forall |i: int| start <= i < next ==> #[trigger] entries@[i].0@ == first@,
            forall |i: int| start <= i < next ==> #[trigger] entries@[i].1.0 <= entries@[selected as int].1.0,
        decreases entries.len() - next,
    ))]
    while next < entries.len() && entries[next].0 == first {
        if entries[next].1 .0 > entries[selected].1 .0 {
            selected = next;
        }
        next += 1;
    }
    (selected, next)
}

// formal: no decision — Sort exact original keys with cma_types::content_digest::order::sort_entries and emit the entries chosen by cma_sandbox_ops::runtime_key_order::latest_key_run. Case environment_uses_the_profile_credential_mode
pub fn ordered_latest_values<'a, T: Copy>(
    mut entries: Vec<(&'a str, (usize, T))>,
) -> Vec<(&'a str, T)> {
    sort_entries(&mut entries);
    let mut selected = Vec::new();
    let mut start = 0;
    while start < entries.len() {
        let (entry, next) = latest_key_run(&entries, start);
        selected.push((entries[entry].0, entries[entry].1 .1));
        start = next;
    }
    selected
}
