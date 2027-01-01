//! Ordering for the original BSON evidence IDs.

use std::cmp::Ordering;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rows_spec.rs");

// Rule — Use the first unequal UTF-8 byte, with a shorter exact prefix first.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures writer_evidence_key_order_rule(left@, right@, result)))]
pub fn compare_key_bytes(left: &[u8], right: &[u8]) -> Ordering {
    let shared_limit = left.len().min(right.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= shared_limit,
            shared_limit <= left.len(), shared_limit <= right.len(),
            shared_limit == left.len() || shared_limit == right.len(),
            shared_prefix(left@, right@, index as int),
        decreases shared_limit - index
    ))]
    while index < shared_limit {
        if left[index] != right[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn first_difference_directs_order(left: Seq<u8>, right: Seq<u8>, at: int)
                    requires 0 <= at < left.len(), at < right.len(), shared_prefix(left, right, at), left[at] != right[at],
                    ensures key_before(left, right) == (left[at] < right[at]),
                {
                    if left[at] < right[at] {
                        assert(exists|i: int| 0 <= i < left.len() && i < right.len()
                            && #[trigger] left[i] < right[i] && shared_prefix(left, right, i));
                    } else {
                        assert forall|i: int| 0 <= i < left.len() && i < right.len() && #[trigger] left[i] < right[i]
                            implies !shared_prefix(left, right, i) by {
                            if i < at {
                                assert(left[i] == right[i]);
                            } else if at < i {
                                assert(left[at] != right[at]);
                            }
                        }
                    }
                }
                first_difference_directs_order(left@, right@, index as int);
                first_difference_directs_order(right@, left@, index as int);
            }
            return if left[index] < right[index] {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn compare_exact_prefix(left: Seq<u8>, right: Seq<u8>, common: int)
            requires 0 <= common <= left.len(), common <= right.len(), shared_prefix(left, right, common),
                common == left.len() || common == right.len(),
            ensures key_before(left, right) == (left.len() < right.len()),
                key_before(right, left) == (right.len() < left.len()),
                (left == right) == (left.len() == right.len()),
        {
            if left.len() == right.len() {
                assert(left =~= right);
            }
        }
        compare_exact_prefix(left@, right@, shared_limit as int);
    }
    left.len().cmp(&right.len())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct KeyedRow<Row> {
    pub key: Vec<u8>,
    pub row: Row,
}

// Rule — Locate the exact key or the unique gap in the sorted entries.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires rows_are_ordered(rows@),
    ensures writer_evidence_row_location_rule(rows@, key@, result),
))]
pub fn locate<Row>(rows: &[KeyedRow<Row>], key: &[u8]) -> Result<usize, usize> {
    let mut lower = 0;
    let mut upper = rows.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant lower <= upper <= rows.len(), rows_are_ordered(rows@),
            forall|i: int| 0 <= i < lower ==> key_before(#[trigger] rows@[i].key@, key@),
            forall|i: int| upper <= i < rows.len() ==> key_before(key@, #[trigger] rows@[i].key@),
        decreases upper - lower,
    ))]
    while lower < upper {
        let middle = lower + (upper - lower) / 2;
        let order = compare_key_bytes(&rows[middle].key, key);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            proof fn key_order_transitive(a: Seq<u8>, b: Seq<u8>, c: Seq<u8>)
                requires key_before(a, b), key_before(b, c)
                ensures key_before(a, c)
            {
                let i = if a.len() < b.len() && shared_prefix(a, b, a.len() as int) {
                    a.len() as int
                } else {
                    choose|i: int| 0 <= i < a.len() && i < b.len()
                        && #[trigger] a[i] < b[i] && shared_prefix(a, b, i)
                };
                let j = if b.len() < c.len() && shared_prefix(b, c, b.len() as int) {
                    b.len() as int
                } else {
                    choose|j: int| 0 <= j < b.len() && j < c.len()
                        && #[trigger] b[j] < c[j] && shared_prefix(b, c, j)
                };
                let first = if i < j { i } else { j };
                assert(shared_prefix(a, c, first)) by {
                    assert forall|k: int| 0 <= k < first implies #[trigger] a[k] == c[k] by {
                        assert(a[k] == b[k] && b[k] == c[k]);
                    }
                }
                if first < a.len() {
                    assert(0 <= first < a.len() && first < c.len() && a[first] < c[first]) by {
                        if i < j {
                            assert(a[i] < b[i] && b[i] == c[i]);
                        } else if j < i {
                            assert(a[j] == b[j] && b[j] < c[j]);
                        } else {
                            assert(a[i] < b[i] && b[i] < c[i]);
                        }
                    }
                    assert(exists|k: int| 0 <= k < a.len() && k < c.len()
                        && #[trigger] a[k] < c[k] && shared_prefix(a, c, k));
                }
            }
            if order is Less {
                assert forall|i: int| lower <= i <= middle implies key_before(#[trigger] rows@[i].key@, key@) by {
                    if i < middle {
                        assert(key_before(rows@[i].key@, rows@[middle as int].key@));
                        key_order_transitive(rows@[i].key@, rows@[middle as int].key@, key@);
                    }
                }
            } else if order is Greater {
                assert forall|i: int| middle <= i < upper implies key_before(key@, #[trigger] rows@[i].key@) by {
                    if middle < i {
                        assert(key_before(rows@[middle as int].key@, rows@[i].key@));
                        key_order_transitive(key@, rows@[middle as int].key@, rows@[i].key@);
                    }
                }
            }
        }
        match order {
            Ordering::Less => lower = middle + 1,
            Ordering::Greater => upper = middle,
            Ordering::Equal => return Ok(middle),
        }
    }
    Err(lower)
}

// Rule — Retain the latest value for the incoming key and preserve all other rows in order.
#[cfg_attr(verus_keep_ghost, verus_spec(
    requires rows_are_ordered(old(rows)@),
    ensures writer_evidence_row_update_rule(old(rows)@, incoming, final(rows)@),
))]
pub fn upsert<Row>(rows: &mut Vec<KeyedRow<Row>>, incoming: KeyedRow<Row>) {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost before = rows@; }
    match locate(rows.as_slice(), &incoming.key) {
        Ok(position) => {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof_decl! { let ghost replacement = incoming; }
            rows[position] = incoming;
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn update_preserves_order<Row>(
                    before: Seq<KeyedRow<Row>>, after: Seq<KeyedRow<Row>>, incoming: KeyedRow<Row>, at: int,
                )
                    requires 0 <= at < before.len(), rows_are_ordered(before), before[at].key@ == incoming.key@,
                        after == before.update(at, incoming),
                    ensures writer_evidence_row_update_rule(before, incoming, after),
                {
                    assert(after[at] == incoming);
                    assert forall|i: int, j: int| 0 <= i < j < after.len()
                        implies key_before(#[trigger] after[i].key@, #[trigger] after[j].key@) by {
                        assert(after[i].key@ == before[i].key@);
                        assert(after[j].key@ == before[j].key@);
                    }
                    assert(after == before.update(at, after[at]));
                }
                update_preserves_order(before, rows@, replacement, position as int);
            }
        }
        Err(position) => {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof_decl! { let ghost addition = incoming; }
            rows.insert(position, incoming);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn insertion_preserves_order<Row>(
                    before: Seq<KeyedRow<Row>>, after: Seq<KeyedRow<Row>>, incoming: KeyedRow<Row>, at: int,
                )
                    requires 0 <= at <= before.len(), rows_are_ordered(before),
                        key_gap(before, incoming.key@, at),
                        after == before.insert(at, incoming),
                    ensures writer_evidence_row_update_rule(before, incoming, after),
                {
                    assert(after[at] == incoming);
                    assert forall|i: int, j: int| 0 <= i < j < after.len()
                        implies key_before(#[trigger] after[i].key@, #[trigger] after[j].key@) by {
                        let old_i = if i < at { i } else { i - 1 };
                        let old_j = if j < at { j } else { j - 1 };
                        if i == at {
                            assert(after[j] == before[old_j]);
                            assert(key_before(incoming.key@, before[old_j].key@));
                        } else if j == at {
                            assert(after[i] == before[old_i]);
                            assert(0 <= old_i < at);
                            assert(key_before(before[old_i].key@, incoming.key@));
                        } else {
                            assert(after[i] == before[old_i] && after[j] == before[old_j]);
                            assert(key_before(before[old_i].key@, before[old_j].key@));
                        }
                    }
                    assert(after == before.insert(at, after[at]));
                }
                insertion_preserves_order(before, rows@, addition, position as int);
            }
        }
    }
}
