//! The longest text that fits a byte limit without breaking a character.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("semantic_output_spec.rs");

// Rule — Append the longest complete UTF-8 prefix that fits the remaining byte limit.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures appended_bounded_text(old(target), value, limit, final(target)),
))]
pub fn append_bounded(target: &mut String, value: &str, limit: usize) {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost previous = target@; }
    let used = target.as_str().as_bytes().len();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(used == encode_utf8(target@).len());
    }
    if used >= limit {
        return;
    }
    let prefix = bounded_prefix(value, limit - used);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(bounded_prefix_rule(value, (limit - used) as usize, prefix@));
    }
    target.push_str(prefix);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(exists |chosen: Seq<char>| #[trigger] bounded_prefix_rule(value, (limit - used) as usize, chosen)
            && target@ =~= previous + chosen);
    }
}

// Rule — Copy precisely the longest complete UTF-8 prefix within the byte limit.
#[cfg_attr(verus_keep_ghost, verus_spec(prefix =>
    ensures bounded_prefix_copy_rule(value, limit, prefix@),
))]
pub fn bounded_ref(value: &str, limit: usize) -> String {
    bounded_prefix(value, limit).to_owned()
}

// Rule — Borrow exactly the longest complete UTF-8 prefix within the byte limit.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(prefix =>
    ensures bounded_prefix_rule(value, limit, prefix@),
))]
pub fn bounded_prefix(value: &str, limit: usize) -> &str {
    let len = value.as_bytes().len();
    let ceiling = if len <= limit { len } else { limit };
    let mut end = ceiling;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        encode_utf8_valid_utf8(value@);
        is_char_boundary_start_end_of_seq(value.spec_bytes());
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant end <= ceiling,
            ceiling <= limit && ceiling <= value.spec_bytes().len(),
            ceiling == limit || ceiling == value.spec_bytes().len(),
            valid_utf8(value.spec_bytes()),
            is_char_boundary(value.spec_bytes(), 0),
            forall |i: int| end < i <= ceiling ==> !#[trigger] is_char_boundary(value.spec_bytes(), i),
        decreases end,
    ))]
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value.split_at(end).0
}
