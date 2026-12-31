#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("selection_spec.rs");

use super::{rules::public_label_bytes, trim::trim_bounds};

/// Select the original bytes a public label may expose.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures owner_label_selection(subject@, name, result)
))]
pub fn select_public_label(subject: &str, name: Option<&str>) -> Option<(usize, usize)> {
    let Some(name) = name else {
        return None;
    };
    let bounds = trim_bounds(name);
    let Some((start, end)) = bounds else {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall |start: usize, end: usize|
                !#[trigger] publishable_label(subject@, name, start, end) by {
                if publishable_label(subject@, name, start, end) {
                    let edges = choose |edges: (int, int)| #[trigger] trim_edges(name@, edges.0, edges.1)
                        && start as int == encoded_end(name@, edges.0)
                        && end as int == encoded_end(name@, edges.1 + 1);
                    assert(unicode_whitespace(name@[edges.0]));
                }
            };
        }
        return None;
    };
    let bytes = name.as_bytes();
    let selected = &bytes[start..end];
    if public_label_bytes(selected, subject.as_bytes()) {
        Some((start, end))
    } else {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            proof fn trim_result_is_unique(
                text: Seq<char>, a: Option<(usize, usize)>, b: Option<(usize, usize)>,
            )
                requires exact_trim_bytes(text, a), exact_trim_bytes(text, b),
                ensures a == b,
            {
                match (a, b) {
                    (Some((a_start, a_end)), Some((b_start, b_end))) => {
                        let x = choose |edges: (int, int)| #[trigger] trim_edges(text, edges.0, edges.1)
                            && a_start as int == encoded_end(text, edges.0)
                            && a_end as int == encoded_end(text, edges.1 + 1);
                        let y = choose |edges: (int, int)| #[trigger] trim_edges(text, edges.0, edges.1)
                            && b_start as int == encoded_end(text, edges.0)
                            && b_end as int == encoded_end(text, edges.1 + 1);
                        if x.0 != y.0 {
                            let first = if x.0 < y.0 { x.0 } else { y.0 };
                            assert(unicode_whitespace(text[first]));
                            assert(!unicode_whitespace(text[first]));
                        }
                        if x.1 != y.1 {
                            let last = if x.1 > y.1 { x.1 } else { y.1 };
                            assert(unicode_whitespace(text[last]));
                            assert(!unicode_whitespace(text[last]));
                        }
                    },
                    (Some((start, end)), None) | (None, Some((start, end))) => {
                        let record = choose |edges: (int, int)| #[trigger] trim_edges(text, edges.0, edges.1)
                            && start as int == encoded_end(text, edges.0)
                            && end as int == encoded_end(text, edges.1 + 1);
                        assert(unicode_whitespace(text[record.0]));
                        assert(!unicode_whitespace(text[record.0]));
                    },
                    (None, None) => (),
                }
            }

            proof fn reject_label(subject: Seq<char>, name: &str, bounds: Option<(usize, usize)>)
                requires
                    exact_trim_bytes(name@, bounds),
                    match bounds {
                        None => true,
                        Some((start, end)) =>
                            !public_label_rule(name.spec_bytes().subrange(start as int, end as int), encode_utf8(subject)),
                    },
                ensures owner_label_selection(subject, Some(name), None),
            {
                assert forall |start: usize, end: usize| !#[trigger] publishable_label(subject, name, start, end) by {
                    if publishable_label(subject, name, start, end) {
                        trim_result_is_unique(name@, bounds, Some((start, end)));
                    }
                };
            }

            reject_label(subject@, name, bounds);
        }
        None
    }
}

/// Borrow the exact accepted label from the original directory value.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures public_name_rule(subject@, name, result)
))]
pub fn public_name<'a>(subject: &str, name: Option<&'a str>) -> Option<&'a str> {
    let (Some(name), Some((start, end))) = (name, select_public_label(subject, name)) else {
        return None;
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn prefix_is_boundary(text: Seq<char>, index: int)
            requires 0 <= index <= text.len(),
            ensures vstd::utf8::is_char_boundary(encode_utf8(text), encoded_end(text, index)),
        {
            let prefix = text.take(index);
            let suffix = text.skip(index);
            let bytes = encode_utf8(text);
            let first = encode_utf8(prefix);
            let last = encode_utf8(suffix);
            assert(prefix + suffix =~= text);
            vstd::utf8::encode_utf8_concat(prefix, suffix);
            vstd::utf8::encode_utf8_valid_utf8(text);
            if last.len() == 0 {
                assert(first.len() == bytes.len());
                vstd::utf8::is_char_boundary_start_end_of_seq(bytes);
            } else {
                vstd::utf8::encode_utf8_valid_utf8(suffix);
                vstd::utf8::is_char_boundary_start_end_of_seq(last);
                vstd::utf8::is_char_boundary_iff_not_is_continuation_byte(last, 0);
                assert(bytes[first.len() as int] == last[0]);
                vstd::utf8::is_char_boundary_iff_not_is_continuation_byte(bytes, first.len() as int);
            }
        }

        proof fn trimmed_utf8_boundaries(text: Seq<char>, start: usize, end: usize)
            requires exact_trim_bytes(text, Some((start, end))),
            ensures
                vstd::utf8::is_char_boundary(encode_utf8(text), start as int),
                vstd::utf8::is_char_boundary(encode_utf8(text), end as int),
        {
            let edges = choose |edges: (int, int)| #[trigger] trim_edges(text, edges.0, edges.1)
                && start as int == encoded_end(text, edges.0)
                && end as int == encoded_end(text, edges.1 + 1);
            prefix_is_boundary(text, edges.0);
            prefix_is_boundary(text, edges.1 + 1);
        }

        trimmed_utf8_boundaries(name@, start, end);
    }
    let (through_end, _) = name.split_at(end);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let bytes = name.spec_bytes();
        vstd::utf8::encode_utf8_valid_utf8(name@);
        vstd::utf8::lemma_is_char_boundary_prefix(bytes, start as int, end as int);
        assert(through_end.spec_bytes() =~= bytes.take(end as int));
    }
    let (_, label) = through_end.split_at(start);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(publishable_label(subject@, name, start, end));
        let source_bytes = name.spec_bytes();
        let chosen_bytes = source_bytes.subrange(start as int, end as int);
        assert(through_end.spec_bytes().skip(start as int) =~= chosen_bytes);
        assert(label.spec_bytes() =~= chosen_bytes);
        assert(exists |bounds: (usize, usize)|
            #[trigger] publishable_label(subject@, name, bounds.0, bounds.1)
                && label.spec_bytes() == name.spec_bytes().subrange(bounds.0 as int, bounds.1 as int)) by {
            let chosen = (start, end);
            assert(publishable_label(subject@, name, chosen.0, chosen.1));
        };
    }
    Some(label)
}

/// Empty pages do not acquire a directory read.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures owner_name_lookup_rule(count, result)
))]
pub fn owner_name_lookup_needed(count: usize) -> bool {
    count != 0
}
