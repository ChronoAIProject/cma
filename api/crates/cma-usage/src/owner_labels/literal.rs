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
        ::vstd::prelude::proof! { reduce_extension(needle@, original as int, matched as int, shorter as int, byte); }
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
        ::vstd::prelude::proof! { extend_border(needle@, used as int, matched as int, next as int); }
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
        ::vstd::prelude::proof! { extend_match(text@, used as int, needle@, matched as int, next as int); }
        if next == needle.len() {
            return true;
        }
        matched = next;
        used += 1;
    }
    false
}
