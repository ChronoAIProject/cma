#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("projection_spec.rs");

/// Rule — Emit every visible row in its original order without changing its contents.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ordered_results_result(rows@, result@)))]
#[allow(clippy::manual_flatten)] // Verus models the unflattened iterator.
pub fn ordered_results<T>(rows: Vec<Option<T>>) -> Vec<T> {
    let mut output = Vec::new();
    #[cfg_attr(verus_keep_ghost, verus_spec(iter =>
        invariant iter.seq() == rows@, output@ == visible_rows(rows@.take(iter.index())),
        ensures iter.seq() == rows@, output@ == visible_rows(rows@.take(iter.index())),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&iter.iter).len()
    ))]
    for row in rows {
        if let Some(value) = row {
            output.push(value);
        }
    }
    output
}
