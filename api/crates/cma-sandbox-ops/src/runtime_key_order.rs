//! Original profile values and retained reaches in their stable key order.

use cma_types::content_digest::order::sort_entries;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_key_order_spec.rs");

/// Rule — Use the greatest original index in the key run, keeping its first occurrence on a tie.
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
            forall |i: int| start <= i < selected ==> #[trigger] entries@[i].1.0 < entries@[selected as int].1.0,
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

// Rule — Sort the original key and value pairs, emitting exactly the first maximal original index of each run.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures ordered_latest_values_rule(entries@, result@),
))]
pub fn ordered_latest_values<'a, T: Copy>(
    mut entries: Vec<(&'a str, (usize, T))>,
) -> Vec<(&'a str, T)> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost input = entries@;
        let ghost mut runs: Seq<(usize, usize)> = Seq::empty();
    }
    sort_entries(entries.as_mut_slice());
    let mut selected = Vec::new();
    let mut start = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            ordered_permutation(input, entries@),
            start <= entries.len(),
            run_witness(entries@, selected@, start as nat, runs),
        decreases entries.len() - start,
    ))]
    while start < entries.len() {
        let (entry, next) = latest_key_run(entries.as_slice(), start);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            append_run(entries@, selected@, runs, start, (entry, next));
            runs = runs.push((entry, next));
        }
        selected.push((entries[entry].0, entries[entry].1 .1));
        start = next;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(run_witness(entries@, selected@, entries@.len(), runs));
        assert(latest_prefix(entries@, selected@, entries@.len()));
        assert(ordered_latest_values_rule(input, selected@));
    }
    selected
}
