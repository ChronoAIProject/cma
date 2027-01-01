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
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let all = rows@;
            let end = iter.index();
            assert(
                visible_rows(all.take(end + 1))
                    == match all[end] {
                        Some(value) => visible_rows(all.take(end)).push(value),
                        None => visible_rows(all.take(end)),
                    }
            ) by {
                assert(all.take(end + 1).drop_last() =~= all.take(end));
                assert(all.take(end + 1).last() == all[end]);
            }
        }
        if let Some(value) = row {
            output.push(value);
        }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(rows@.take(rows@.len() as int) =~= rows@);
        assert(output@ == visible_rows(rows@));
    }
    output
}
