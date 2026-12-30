//! Read bounds for the Agent artifact list and its lookahead row.

use std::cmp::Ordering;

use crate::agent_artifact_policy::{artifact_binding_matches, ArtifactBindingView};
use crate::rules::after_cursor;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_artifact_store_page_spec.rs");

/// A storage read selects one extra row and retains the original cursor.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ArtifactStorePage<'a> {
    pub take: usize,
    pub cursor: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_store_page_result(limit, cursor, result)))]
pub fn artifact_store_page(limit: u16, cursor: Option<&str>) -> ArtifactStorePage<'_> {
    ArtifactStorePage {
        take: limit as usize + 1,
        cursor,
    }
}

/// A row belongs to the requested binding and advances past the cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_store_row_matches_result(same_binding, id, cursor, result)))]
pub fn artifact_store_row_matches(same_binding: bool, id: &str, cursor: Option<&str>) -> bool {
    same_binding
        && match cursor {
            None => true,
            Some(cursor) => after_cursor(id.as_bytes(), cursor.as_bytes()),
        }
}

/// Keep only rows under the requested custody and strictly after the cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_store_candidate_result(retained, requested, id, cursor, result)))]
pub(crate) fn artifact_store_candidate(
    retained: ArtifactBindingView<'_>,
    requested: ArtifactBindingView<'_>,
    id: &str,
    cursor: Option<&str>,
) -> bool {
    artifact_store_row_matches(artifact_binding_matches(retained, requested), id, cursor)
}

/// Compare raw ID bytes and preserve iterator order when IDs are equal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_page_key_order_result(left, right, result)))]
pub(crate) fn compare_artifact_page_keys(left: (&[u8], usize), right: (&[u8], usize)) -> Ordering {
    let (left_id, left_index) = left;
    let (right_id, right_index) = right;
    let common = left_id.len().min(right_id.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= common, common <= left_id.len(), common <= right_id.len(),
            common == left_id.len() || common == right_id.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] left_id@[i] == right_id@[i],
        decreases common - index
    ))]
    while index < common {
        if left_id[index] != right_id[index] {
            let left_is_less = left_id[index] < right_id[index];
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(page_key_order_at(left_id@, right_id@, index as int)) by {
                    assert forall|i: int| 0 <= i < index implies
                        #[trigger] page_key_digit(left_id@, i) == page_key_digit(right_id@, i) by {
                        assert(left_id@[i] == right_id@[i]);
                    }
                }
                assert(page_key_order_at(right_id@, left_id@, index as int)) by {
                    assert forall|i: int| 0 <= i < index implies
                        #[trigger] page_key_digit(right_id@, i) == page_key_digit(left_id@, i) by {
                        assert(right_id@[i] == left_id@[i]);
                    }
                }
                assert(left_id@ != right_id@);
                assert(artifact_page_key_less(left, right) == left_is_less
                    && artifact_page_key_less(right, left) == !left_is_less) by {
                    let position = index as int;
                    if left_is_less {
                        assert(page_key_smaller_at(left_id@, right_id@, position));
                        assert(page_key_less(left_id@, right_id@));
                        if page_key_less(right_id@, left_id@) {
                            let other = choose|i: int| page_key_smaller_at(right_id@, left_id@, i);
                            if other < position {
                                assert(page_key_digit(left_id@, other) == page_key_digit(right_id@, other));
                            } else if position < other {
                                assert(page_key_digit(right_id@, position) == page_key_digit(left_id@, position));
                            }
                            assert(false);
                        }
                    } else {
                        assert(page_key_smaller_at(right_id@, left_id@, position));
                        assert(page_key_less(right_id@, left_id@));
                        if page_key_less(left_id@, right_id@) {
                            let other = choose|i: int| page_key_smaller_at(left_id@, right_id@, i);
                            if other < position {
                                assert(page_key_digit(right_id@, other) == page_key_digit(left_id@, other));
                            } else if position < other {
                                assert(page_key_digit(left_id@, position) == page_key_digit(right_id@, position));
                            }
                            assert(false);
                        }
                    }
                }
            }
            return if left_is_less { Ordering::Less } else { Ordering::Greater };
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(page_key_order_at(left_id@, right_id@, common as int)) by {
            assert forall|i: int| 0 <= i < common implies
                #[trigger] page_key_digit(left_id@, i) == page_key_digit(right_id@, i) by {
                assert(left_id@[i] == right_id@[i]);
            }
        }
        assert(page_key_order_at(right_id@, left_id@, common as int)) by {
            assert forall|i: int| 0 <= i < common implies
                #[trigger] page_key_digit(right_id@, i) == page_key_digit(left_id@, i) by {
                assert(right_id@[i] == left_id@[i]);
            }
        }
        assert forall|i: int| 0 <= i < right_id@.len() implies
            !(#[trigger] page_key_smaller_at(left_id@, right_id@, i))
            || left_id@.len() < right_id@.len() by {
            assert(i < common || left_id@.len() < right_id@.len());
        }
        assert forall|i: int| 0 <= i < left_id@.len() implies
            !(#[trigger] page_key_smaller_at(right_id@, left_id@, i))
            || right_id@.len() < left_id@.len() by {
            assert(i < common || right_id@.len() < left_id@.len());
        }
        if left_id.len() == right_id.len() {
            assert(left_id@ =~= right_id@);
        } else if left_id.len() < right_id.len() {
            assert(page_key_smaller_at(left_id@, right_id@, common as int));
        } else {
            assert(page_key_smaller_at(right_id@, left_id@, common as int));
        }
    }
    if left_id.len() != right_id.len() {
        left_id.len().cmp(&right_id.len())
    } else {
        left_index.cmp(&right_index)
    }
}

/// Number selected rows in iterator order, then take the requested prefix of their stable ID order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_page_ordered_prefix_result(rows@, take, result@)))]
pub(crate) fn artifact_page_ordered_prefix<'a, T>(
    rows: Vec<(&'a [u8], T)>,
    take: usize,
) -> Vec<(&'a [u8], usize, T)> {
    let mut ranked = Vec::with_capacity(rows.len());
    #[cfg_attr(verus_keep_ghost, verus_spec(iter =>
        invariant iter.seq() == rows@,
            ranked@ == numbered_artifact_rows(rows@).take(iter.index()),
        ensures iter.seq() == rows@, ranked@ == numbered_artifact_rows(rows@).take(iter.index()),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&iter.iter).len()
    ))]
    for (id, row) in rows {
        let position = ranked.len();
        ranked.push((id, position, row));
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let numbered = numbered_artifact_rows(rows@);
            assert(numbered.take(iter.index()).push((id, position, row))
                =~= numbered.take(iter.index() + 1));
        }
    }
    let (compare,) = (
        #[cfg_attr(verus_keep_ghost, verus_spec(result: Ordering => ensures
            artifact_page_key_order_result((left.0, left.1), (right.0, right.1), result)
        ))]
        |left: &(&[u8], usize, T), right: &(&[u8], usize, T)| {
            compare_artifact_page_keys((left.0, left.1), (right.0, right.1))
        },
    );
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost relation = compare; }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        use vstd::std_specs::slice::cmp_fn_total_on;
        let entries = ranked@;
        assert(entries =~= numbered_artifact_rows(rows@));
        assert(cmp_fn_total_on(compare, entries)) by {
            assert forall|i: int, j: int, x: Ordering, y: Ordering|
                #![trigger call_ensures(compare, (&entries[i], &entries[j]), x), call_ensures(compare, (&entries[j], &entries[i]), y)]
                0 <= i < entries.len() && 0 <= j < entries.len()
                    && call_ensures(compare, (&entries[i], &entries[j]), x)
                    && call_ensures(compare, (&entries[j], &entries[i]), y)
                implies y == match x { Ordering::Less => Ordering::Greater,
                    Ordering::Equal => Ordering::Equal, Ordering::Greater => Ordering::Less } by {
                let left = (entries[i].0, entries[i].1);
                let right = (entries[j].0, entries[j].1);
                assert(artifact_page_key_order_result(left, right, x));
                assert(artifact_page_key_order_result(right, left, y));
            }
            assert forall|i: int, j: int, x: Ordering, y: Ordering|
                #![trigger call_ensures(compare, (&entries[i], &entries[j]), x), call_ensures(compare, (&entries[i], &entries[j]), y)]
                0 <= i < entries.len() && 0 <= j < entries.len()
                    && call_ensures(compare, (&entries[i], &entries[j]), x)
                    && call_ensures(compare, (&entries[i], &entries[j]), y)
                implies x == y by {
                let left = (entries[i].0, entries[i].1);
                let right = (entries[j].0, entries[j].1);
                assert(artifact_page_key_order_result(left, right, x));
                assert(artifact_page_key_order_result(left, right, y));
            }
            assert forall|i: int, j: int, k: int, x: Ordering, y: Ordering, z: Ordering|
                #![trigger call_ensures(compare, (&entries[i], &entries[j]), x), call_ensures(compare, (&entries[j], &entries[k]), y), call_ensures(compare, (&entries[i], &entries[k]), z)]
                0 <= i < entries.len() && 0 <= j < entries.len() && 0 <= k < entries.len()
                    && call_ensures(compare, (&entries[i], &entries[j]), x)
                    && call_ensures(compare, (&entries[j], &entries[k]), y)
                    && call_ensures(compare, (&entries[i], &entries[k]), z)
                    && x != Ordering::Greater && y != Ordering::Greater
                implies z != Ordering::Greater && ((x is Less || y is Less) ==> z is Less) by {
                let left = (entries[i].0, entries[i].1);
                let middle = (entries[j].0, entries[j].1);
                let right = (entries[k].0, entries[k].1);
                assert(artifact_page_key_order_result(left, middle, x));
                assert(artifact_page_key_order_result(middle, right, y));
                assert(artifact_page_key_order_result(left, right, z));
                if x is Less && y is Less {
                    assert(artifact_page_key_less(left, right)) by {
                        if page_key_less(left.0@, middle.0@) && page_key_less(middle.0@, right.0@) {
                            let a = choose|a: int| page_key_smaller_at(left.0@, middle.0@, a);
                            let b = choose|b: int| page_key_smaller_at(middle.0@, right.0@, b);
                            let first = if a < b { a } else { b };
                            assert(page_key_order_at(left.0@, right.0@, first)) by {
                                assert forall|n: int| 0 <= n < first implies
                                    #[trigger] page_key_digit(left.0@, n) == page_key_digit(right.0@, n) by {
                                    assert(page_key_digit(left.0@, n) == page_key_digit(middle.0@, n));
                                    assert(page_key_digit(middle.0@, n) == page_key_digit(right.0@, n));
                                }
                            }
                            if a < b {
                                assert(page_key_digit(middle.0@, first) == page_key_digit(right.0@, first));
                            } else if b < a {
                                assert(page_key_digit(left.0@, first) == page_key_digit(middle.0@, first));
                            }
                            assert(page_key_smaller_at(left.0@, right.0@, first));
                        }
                    }
                }
            }
        }
    }
    ranked.as_mut_slice().sort_unstable_by(compare);
    let keep = take.min(ranked.len());
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost ordered = ranked@; }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        use vstd::std_specs::slice::compare_le;
        assert(ordered.len() == rows@.len());
        assert(ordered.to_multiset() == numbered_artifact_rows(rows@).to_multiset());
        assert forall|i: int, j: int| #![trigger ordered[i], ordered[j]]
            0 <= i < j < ordered.len() implies !artifact_page_key_less(
                (ordered[j].0, ordered[j].1), (ordered[i].0, ordered[i].1)) by {
            let left = ordered[i];
            let right = ordered[j];
            if artifact_page_key_less((right.0, right.1), (left.0, left.1)) {
                assert(compare_le(relation, left, right));
                assert(call_ensures(relation, (&left, &right), Ordering::Greater));
            }
        }
        assert(ordered.take(keep as int) =~= ordered.subrange(0, keep as int));
        assert(artifact_page_ordered_prefix_result(rows@, take, ordered.take(keep as int)));
    }
    ranked.truncate(keep);
    ranked
}
