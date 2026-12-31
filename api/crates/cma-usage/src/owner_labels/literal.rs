#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("literal_spec.rs");

/// Extend the longest matching prefix by one byte, following the prefix borders.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires original < needle.len(), original <= borders.len(), border_table(needle@, borders@),
    ensures prefix_extension_rule(needle@, original, byte, result)
))]
pub fn extend_prefix(needle: &[u8], borders: &[usize], original: usize, byte: u8) -> usize {
    let mut matched = original;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            matched <= original < needle.len(),
            matched <= borders.len(),
            border_table(needle@, borders@),
            ends_with_prefix(needle@, original as int, needle@, matched as int),
            forall |k: int| matched < k <= original ==> !#[trigger] extension(needle@, original as int, byte, k + 1),
        decreases matched
    ))]
    loop {
        if needle[matched] == byte {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(extension(needle@, original as int, byte, matched as int + 1));
                assert forall |k: int| matched as int + 1 < k <= original as int + 1
                    implies !#[trigger] extension(needle@, original as int, byte, k) by {
                    assert(matched < k - 1 <= original);
                    assert(!extension(needle@, original as int, byte, (k - 1) + 1));
                };
            }
            return matched + 1;
        }
        if matched == 0 {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert forall |k: int| 0 < k <= original as int + 1
                    implies !#[trigger] extension(needle@, original as int, byte, k) by {
                    if k > 1 { assert(!extension(needle@, original as int, byte, (k - 1) + 1)); }
                };
            }
            return 0;
        }
        let shorter = borders[matched - 1];
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            proof fn nested_suffix(
                text: Seq<u8>, end: int, needle: Seq<u8>, length: int, shorter: int,
            )
                requires ends_with_prefix(text, end, needle, length), 0 <= shorter <= length,
                ensures ends_with_prefix(text, end, needle, shorter)
                    <==> ends_with_prefix(needle, length, needle, shorter),
            {
                assert forall |i: int| 0 <= i < shorter implies
                    #[trigger] text[end - shorter + i] == needle[length - shorter + i] by {
                    assert(0 <= length - shorter + i < length);
                };
            }

            proof fn reduce_extension(needle: Seq<u8>, original: int, current: int, next: int, byte: u8)
                requires
                    ends_with_prefix(needle, original, needle, current),
                    maximal_border(needle, current, next),
                    needle[current] != byte,
                ensures
                    ends_with_prefix(needle, original, needle, next),
                    forall |k: int| next < k <= current ==> !#[trigger] extension(needle, original, byte, k + 1),
            {
                nested_suffix(needle, original, needle, current, next);
                assert forall |k: int| next < k <= current implies !#[trigger] extension(needle, original, byte, k + 1) by {
                    nested_suffix(needle, original, needle, current, k);
                    if k < current {
                        assert(!border(needle, current, k));
                    }
                };
            }

            reduce_extension(needle@, original as int, matched as int, shorter as int, byte);
        }
        matched = shorter;
    }
}

/// Each entry is the longest proper prefix ending at that position.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures border_build_rule(needle@, result@)
))]
pub fn build_borders(needle: &[u8]) -> Vec<usize> {
    let mut borders = Vec::new();
    if needle.is_empty() {
        return borders;
    }
    borders.push(0);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(border(needle@, 1, 0));
        assert(maximal_border(needle@, 1, 0));
    }
    let mut matched = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            1 <= borders.len() <= needle.len(),
            matched == borders@[borders@.len() - 1],
            border_table(needle@, borders@),
        decreases needle.len() - borders.len()
    ))]
    while borders.len() < needle.len() {
        let used = borders.len();
        let byte = needle[used];
        let next = extend_prefix(needle, borders.as_slice(), matched, byte);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            proof fn nested_suffix(
                text: Seq<u8>, end: int, needle: Seq<u8>, length: int, shorter: int,
            )
                requires ends_with_prefix(text, end, needle, length), 0 <= shorter <= length,
                ensures ends_with_prefix(text, end, needle, shorter)
                    <==> ends_with_prefix(needle, length, needle, shorter),
            {
                assert forall |i: int| 0 <= i < shorter implies
                    #[trigger] text[end - shorter + i] == needle[length - shorter + i] by {
                    assert(0 <= length - shorter + i < length);
                };
            }

            proof fn suffix_extension(text: Seq<u8>, end: int, needle: Seq<u8>, k: int)
                requires 0 <= end < text.len(), 0 < k <= needle.len(),
                ensures ends_with_prefix(text, end + 1, needle, k) <==>
                    (ends_with_prefix(text, end, needle, k - 1) && needle[k - 1] == text[end]),
            {
                if ends_with_prefix(text, end + 1, needle, k) {
                    assert(needle[k - 1] == text[end]);
                } else if ends_with_prefix(text, end, needle, k - 1) && needle[k - 1] == text[end] {
                    assert forall |i: int| 0 <= i < k implies #[trigger] needle[i] == text[end + 1 - k + i] by {
                        if i == k - 1 { assert(end + 1 - k + i == end); }
                    };
                }
            }

            proof fn extend_border(needle: Seq<u8>, end: int, previous: int, next: int)
                requires
                    0 < end < needle.len(),
                    maximal_border(needle, end, previous),
                    best_extension(needle, previous, needle[end], next),
                ensures maximal_border(needle, end + 1, next),
            {
                assert(next <= end);
                if next > 0 {
                    nested_suffix(needle, end, needle, previous, next - 1);
                    suffix_extension(needle, end, needle, next);
                }
                assert(border(needle, end + 1, next));
                assert forall |k: int| next < k < end + 1 implies !#[trigger] border(needle, end + 1, k) by {
                    suffix_extension(needle, end, needle, k);
                    if k - 1 <= previous {
                        nested_suffix(needle, end, needle, previous, k - 1);
                        assert(!extension(needle, previous, needle[end], k));
                    } else {
                        assert(!border(needle, end, k - 1));
                    }
                };
            }

            extend_border(needle@, used as int, matched as int, next as int);
        }
        borders.push(next);
        matched = next;
    }
    borders
}

/// Compare literal bytes without rescanning the same prefix from each offset.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures literal_result(text@, needle@, result)
))]
pub fn has_substring(text: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(ends_with_prefix(text@, 0, needle@, 0)); }
        return true;
    }
    if needle.len() > text.len() {
        return false;
    }
    let borders = build_borders(needle);
    let mut matched = 0;
    let mut used = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            used <= text.len(), 0 < needle.len(), matched < needle.len(),
            borders.len() == needle.len(), border_table(needle@, borders@),
            max_matching_prefix(text@, used as int, needle@, matched as int),
            forall |end: int| 0 <= end <= used ==> !#[trigger] ends_with_prefix(text@, end, needle@, needle@.len() as int),
        decreases text.len() - used
    ))]
    while used < text.len() {
        let byte = text[used];
        let next = extend_prefix(needle, borders.as_slice(), matched, byte);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            proof fn nested_suffix(
                text: Seq<u8>, end: int, needle: Seq<u8>, length: int, shorter: int,
            )
                requires ends_with_prefix(text, end, needle, length), 0 <= shorter <= length,
                ensures ends_with_prefix(text, end, needle, shorter)
                    <==> ends_with_prefix(needle, length, needle, shorter),
            {
                assert forall |i: int| 0 <= i < shorter implies
                    #[trigger] text[end - shorter + i] == needle[length - shorter + i] by {
                    assert(0 <= length - shorter + i < length);
                };
            }

            proof fn suffix_extension(text: Seq<u8>, end: int, needle: Seq<u8>, k: int)
                requires 0 <= end < text.len(), 0 < k <= needle.len(),
                ensures ends_with_prefix(text, end + 1, needle, k) <==>
                    (ends_with_prefix(text, end, needle, k - 1) && needle[k - 1] == text[end]),
            {
                if ends_with_prefix(text, end + 1, needle, k) {
                    assert(needle[k - 1] == text[end]);
                } else if ends_with_prefix(text, end, needle, k - 1) && needle[k - 1] == text[end] {
                    assert forall |i: int| 0 <= i < k implies #[trigger] needle[i] == text[end + 1 - k + i] by {
                        if i == k - 1 { assert(end + 1 - k + i == end); }
                    };
                }
            }

            proof fn extend_match(text: Seq<u8>, end: int, needle: Seq<u8>, previous: int, next: int)
                requires
                    0 <= end < text.len(), previous < needle.len(),
                    max_matching_prefix(text, end, needle, previous),
                    best_extension(needle, previous, text[end], next),
                ensures max_matching_prefix(text, end + 1, needle, next),
            {
                if next > 0 {
                    nested_suffix(text, end, needle, previous, next - 1);
                    suffix_extension(text, end, needle, next);
                }
                assert(ends_with_prefix(text, end + 1, needle, next));
                assert forall |k: int| next < k <= needle.len() implies !#[trigger] ends_with_prefix(text, end + 1, needle, k) by {
                    suffix_extension(text, end, needle, k);
                    if k - 1 <= previous {
                        nested_suffix(text, end, needle, previous, k - 1);
                        assert(!extension(needle, previous, text[end], k));
                    } else {
                        assert(!ends_with_prefix(text, end, needle, k - 1));
                    }
                };
            }

            extend_match(text@, used as int, needle@, matched as int, next as int);
        }
        if next == needle.len() {
            return true;
        }
        matched = next;
        used += 1;
    }
    false
}
