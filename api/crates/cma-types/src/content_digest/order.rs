//! Lexicographic JSON key ordering.

use std::cmp::Ordering;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("order_spec.rs");

/// Rule — Compare the full UTF-8 bytes and put a proper prefix first.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cmp_rule(left@, right@, result)))]
pub fn compare(left: &[u8], right: &[u8]) -> Ordering {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        i <= left.len(), i <= right.len(),
        forall |j:int| 0 <= j < i ==> #[trigger] left@[j] == #[trigger] right@[j],
        decreases left.len() - i
    ))]
    while i < left.len() && i < right.len() {
        if left[i] < right[i] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(first_difference(left@,right@,i as int)); }
            return Ordering::Less;
        }
        if left[i] > right[i] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(first_difference(right@,left@,i as int)); }
            return Ordering::Greater;
        }
        i += 1;
    }
    if left.len() < right.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(first_difference(left@,right@,i as int)); }
        Ordering::Less
    } else if right.len() < left.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(first_difference(right@,left@,i as int)); }
        Ordering::Greater
    } else {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(left@ =~= right@); }
        Ordering::Equal
    }
}

/// Rule — Sort object entries by UTF-8 bytes, preserving every key and paired child.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures ordered_permutation(old(entries)@, final(entries)@)))]
pub fn sort_entries<'a, T>(entries: &mut [(&'a str, T)]) {
    // A tuple element accepts the conditional closure annotation in stable Rust.
    let (cmp,) = (
        #[cfg_attr(verus_keep_ghost, verus_spec(result: Ordering => ensures cmp_rule(a.0.spec_bytes(), b.0.spec_bytes(), result)))]
        |a: &(&'a str, T), b: &(&'a str, T)| compare(a.0.as_bytes(), b.0.as_bytes()),
    );
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn exclusive(a: Seq<u8>, b: Seq<u8>)
            ensures lex_less(a,b) ==> a != b && !lex_less(b,a),
        {
            if lex_less(a,b) {
                let i = choose |i:int| first_difference(a,b,i);
                if lex_less(b,a) {
                    let j = choose |j:int| first_difference(b,a,j);
                    if i < j {
                        assert(symbol(a,i) == symbol(b,i));
                    } else if j < i {
                        assert(symbol(a,j) == symbol(b,j));
                    }
                }
            }
        }

        proof fn transitive(a: Seq<u8>, b: Seq<u8>, c: Seq<u8>)
            requires lex_less(a,b), lex_less(b,c),
            ensures lex_less(a,c),
        {
            let i = choose |i:int| first_difference(a,b,i);
            let j = choose |j:int| first_difference(b,c,j);
            let k = if i <= j { i } else { j };
            if i < j {
                assert(symbol(b,k) == symbol(c,k));
            } else if j < i {
                assert(symbol(a,k) == symbol(b,k));
            }
            assert forall |l:int| 0 <= l < k implies #[trigger] symbol(a,l) == #[trigger] symbol(c,l) by {
                assert(symbol(a,l) == symbol(b,l));
                assert(symbol(b,l) == symbol(c,l));
            }
            assert(first_difference(a,c,k));
        }

        proof fn total(a: Seq<u8>, b: Seq<u8>)
            ensures a == b || lex_less(a,b) || lex_less(b,a),
        {
            if a != b {
                let end = if a.len() < b.len() { b.len() } else { a.len() };
                assert(exists |i:int| 0 <= i < end && symbol(a,i) != symbol(b,i)) by {
                    if a.len() != b.len() {
                        let limit = if a.len() < b.len() { a.len() } else { b.len() };
                        assert(symbol(a,limit as int) != symbol(b,limit as int));
                    } else {
                        assert(exists |i:int| 0 <= i < a.len() && a[i] != b[i]) by {
                            if !(exists |i:int| 0 <= i < a.len() && a[i] != b[i]) {
                                assert(a =~= b);
                            }
                        }
                        let i = choose |i:int| 0 <= i < a.len() && a[i] != b[i];
                        assert(symbol(a,i) != symbol(b,i));
                    }
                }
                let i = choose |i:int| 0 <= i < end && symbol(a,i) != symbol(b,i);
                first_diff_below(a,b,i);
            }
        }

        proof fn first_diff_below(a: Seq<u8>, b: Seq<u8>, i: int)
            requires 0 <= i, symbol(a,i) != symbol(b,i),
            ensures lex_less(a,b) || lex_less(b,a),
            decreases i,
        {
            if exists |j:int| 0 <= j < i && symbol(a,j) != symbol(b,j) {
                let j = choose |j:int| 0 <= j < i && symbol(a,j) != symbol(b,j);
                first_diff_below(a,b,j);
            } else if symbol(a,i) < symbol(b,i) {
                assert(first_difference(a,b,i));
            } else {
                assert(first_difference(b,a,i));
            }
        }

        assert forall |a: Seq<u8>, b: Seq<u8>| #[trigger] cmp_total(a, b) by {
            total(a, b);
        }

        assert(cmp_fn_total_on(cmp, entries@)) by {
            assert forall |i:int,j:int,o1:Ordering,o2:Ordering|
                0 <= i < entries@.len() && 0 <= j < entries@.len()
                && #[trigger] call_ensures(cmp, (&entries@[i], &entries@[j]), o1)
                && #[trigger] call_ensures(cmp, (&entries@[j], &entries@[i]), o2)
                implies o2 == match o1 { Ordering::Less => Ordering::Greater, Ordering::Greater => Ordering::Less,
                    Ordering::Equal => Ordering::Equal }
            by {
                exclusive(entries@[i].0.spec_bytes(),entries@[j].0.spec_bytes());
                exclusive(entries@[j].0.spec_bytes(),entries@[i].0.spec_bytes());
            }
            assert forall |i:int,j:int,o1:Ordering,o2:Ordering|
                0 <= i < entries@.len() && 0 <= j < entries@.len()
                && #[trigger] call_ensures(cmp, (&entries@[i], &entries@[j]), o1)
                && #[trigger] call_ensures(cmp, (&entries@[i], &entries@[j]), o2)
                implies o1 == o2
            by {
                exclusive(entries@[i].0.spec_bytes(),entries@[j].0.spec_bytes());
                exclusive(entries@[j].0.spec_bytes(),entries@[i].0.spec_bytes());
            }
            assert forall |i:int,j:int,k:int,o1:Ordering,o2:Ordering,o3:Ordering|
                0 <= i < entries@.len() && 0 <= j < entries@.len() && 0 <= k < entries@.len()
                && #[trigger] call_ensures(cmp, (&entries@[i], &entries@[j]), o1)
                && #[trigger] call_ensures(cmp, (&entries@[j], &entries@[k]), o2)
                && #[trigger] call_ensures(cmp, (&entries@[i], &entries@[k]), o3)
                && o1 != Ordering::Greater && o2 != Ordering::Greater
                implies o3 != Ordering::Greater && (o1 == Ordering::Less || o2 == Ordering::Less ==> o3 == Ordering::Less)
            by {
                let a = entries@[i].0.spec_bytes();
                let b = entries@[j].0.spec_bytes();
                let c = entries@[k].0.spec_bytes();
                if o1 == Ordering::Less && o2 == Ordering::Less {
                    transitive(a,b,c);
                }
                exclusive(a,c);
            }
        }
    }
    entries.sort_by(cmp);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall |i:int,j:int| 0 <= i < j < entries@.len()
            implies #[trigger] key_order(entries@[i], entries@[j])
        by {
            let a = entries@[i];
            let b = entries@[j];
            assert(cmp_total(a.0.spec_bytes(), b.0.spec_bytes()));
            assert(compare_le(cmp,a,b));
            if lex_less(b.0.spec_bytes(),a.0.spec_bytes()) {
                assert(call_ensures(cmp,(&a,&b),Ordering::Greater));
            }
        }
    }
}
