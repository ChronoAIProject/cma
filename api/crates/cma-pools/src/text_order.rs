//! The byte order of two stored texts.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("text_order_spec.rs");

/// Whether a text comes after another one in the byte order of `str`.
/// Rule — Compare the first differing byte, and let a longer text follow its own beginning.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures text_after_rule(text, other, result),
))]
pub fn text_after(text: &str, other: &str) -> bool {
    let bytes = text.as_bytes();
    let others = other.as_bytes();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes@.len(),
            index <= others@.len(),
            bytes@ == text.spec_bytes(),
            others@ == other.spec_bytes(),
            same_beginning(others@, bytes@, index as int),
        decreases bytes@.len() - index,
    ))]
    while index < bytes.len() && index < others.len() {
        if bytes[index] != others[index] {
            let after = bytes[index] > others[index];
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let at = index as int;
                let left = others@;
                let right = bytes@;
                assert(first_difference(left, right, at));
                if left[at] >= right[at] {
                    assert(!same_beginning(left, right, left.len() as int));
                    assert forall |i: int| #[trigger] first_difference(left, right, i)
                        implies !(left[i] < right[i]) by {
                        if i < at {
                            assert(left[i] == right[i]);
                        } else if at < i {
                            assert(left[at] == right[at]);
                        }
                    }
                }
                assert(text_before(left, right) == (left[at] < right[at]));
            }
            return after;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(forall |i: int| 0 <= i < others@.len() && i < bytes@.len()
            ==> !first_difference(others@, bytes@, i));
    }
    bytes.len() > others.len()
}
