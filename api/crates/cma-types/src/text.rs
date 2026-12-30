//! Unicode predicates used by the shared request types.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("text_spec.rs");

// The byte slice supplies Verus with a length that fits in usize.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures utf8_byte_count(value, r)))]
pub fn byte_len(value: &str) -> usize {
    value.as_bytes().len()
}

/// Return whether the text contains at least one non-whitespace Unicode scalar.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == has_non_whitespace(value@)))]
pub fn nonblank(value: &str) -> bool {
    value.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(r: bool => ensures r == !c.is_whitespace()))]
        |c: char| !c.is_whitespace(),
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == no_edge_whitespace(value@)))]
pub fn trimmed(value: &str) -> bool {
    let mut chars = value.chars();
    match chars.next() {
        None => true,
        Some(first) => {
            !first.is_whitespace() && !chars.next_back().unwrap_or(first).is_whitespace()
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == has_control(value@)))]
pub fn contains_control(value: &str) -> bool {
    value.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(r: bool => ensures r == control(c)))]
        |c: char| c <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&c),
    )
}

// These macros erase proof hints during an ordinary Rust build. The explicit
// imports in text_spec.rs select Verus's proof macros when verification runs.
pub(crate) mod proof_annotations {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($tokens:tt)*) => {};
    }
    #[allow(unused_macros)]
    macro_rules! proof_decl {
        ($($tokens:tt)*) => {};
    }
    pub(crate) use {proof, proof_decl};
}

#[allow(unused_imports)]
use proof_annotations::*;

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures trimmed_length(s, r)))]
pub fn trimmed_byte_len(s: &str) -> usize {
    let mut chars = s.chars();
    let total = byte_len(s);
    let mut length = total;
    let first_width;
    proof_decl! { let ghost mut lower = 0int; }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            length <= total,
            total == s.spec_bytes().len(),
            (length == total) == (lower == 0),
        invariant_except_break
            0 <= lower <= s@.len(),
            chars.remaining() == s@.skip(lower),
            spaces(s@, 0, lower),
            length == encode_utf8(chars.remaining()).len(),
        ensures
            0 <= lower < s@.len(),
            spaces(s@, 0, lower),
            !s@[lower].is_whitespace(),
            chars.remaining() == s@.skip(lower + 1),
            0 < first_width <= length,
            length == first_width + encode_utf8(chars.remaining()).len(),
            first_width == encode_scalar(s@[lower] as u32).len(),
        decreases chars.remaining().len(),
    ))]
    loop {
        proof_decl! { let ghost before = chars.remaining(); }
        let Some(c) = chars.next() else {
            proof! {
                assert(lower == s@.len());
                assert(trim_range(s@,lower,lower));
                assert(s@.subrange(lower,lower) =~= Seq::<char>::empty());
            }
            return 0;
        };
        proof! {
            assert(before.drop_first() =~= s@.skip(lower + 1));
            assert(c == s@[lower]);
        }
        if !c.is_whitespace() {
            first_width = c.len_utf8();
            break;
        }
        length -= c.len_utf8();
        proof! { lower = lower + 1; }
    }
    proof_decl! { let ghost mut upper = s@.len() as int; }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 <= lower < upper <= s@.len(),
            spaces(s@,0,lower),
            spaces(s@,upper,s@.len() as int),
            !s@[lower].is_whitespace(),
            0 < first_width <= length <= total,
            first_width == encode_scalar(s@[lower] as u32).len(),
            length == first_width + encode_utf8(chars.remaining()).len(),
            chars.remaining() == s@.subrange(lower + 1,upper),
            total == s.spec_bytes().len(),
            (length == total) == (lower == 0 && upper == s@.len()),
        decreases chars.remaining().len(),
    ))]
    loop {
        proof_decl! { let ghost before = chars.remaining(); }
        let Some(c) = chars.next_back() else {
            proof! {
                assert(upper == lower + 1);
                assert(trim_range(s@,lower,upper));
                assert(s@.subrange(lower,upper).drop_first() =~= Seq::<char>::empty());
                assert(s@.subrange(lower,upper)[0] == s@[lower]);
                reveal_with_fuel(encode_utf8, 2);
                assert(encode_utf8(s@.subrange(lower,upper)).len() == first_width);
            }
            return first_width;
        };
        proof! {
            assert(before.drop_last() =~= s@.subrange(lower + 1,upper - 1));
            assert(c == s@[upper - 1]);
        }
        if !c.is_whitespace() {
            proof! {
                assert(trim_range(s@,lower,upper));
                assert(s@.subrange(lower,upper).drop_first() =~= before);
            }
            return length;
        }
        proof! {
            assert(chars.remaining().push(c) =~= before);
            encode_utf8_push(chars.remaining(), c);
        }
        length -= c.len_utf8();
        proof! { upper = upper - 1; }
    }
}
