//! Find the byte range of the first matching procfs field.

use crate::rules::{first_status_field, status_line_end};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("status_range_spec.rs");

// Rule — Match the UTF-8 encoding of a Rust whitespace character at the start.
#[cfg_attr(verus_keep_ghost, verus_spec(width => ensures leading_space(bytes@, width)))]
pub fn leading_space_width(bytes: &[u8]) -> usize {
    if !bytes.is_empty() && matches!(bytes[0], 9..=13 | 32) {
        return 1;
    }
    if bytes.len() >= 2 && bytes[0] == 194 && matches!(bytes[1], 133 | 160) {
        return 2;
    }
    if bytes.len() >= 3 {
        let code = (bytes[0], bytes[1], bytes[2]);
        if matches!(
            code,
            (225, 154, 128)
                | (226, 128, 128..=138 | 168 | 169 | 175)
                | (226, 129, 159)
                | (227, 128, 128)
        ) {
            return 3;
        }
    }
    0
}

// Rule — Match the UTF-8 encoding of a Rust whitespace character at the end.
#[cfg_attr(verus_keep_ghost, verus_spec(width => ensures trailing_space(bytes@, width)))]
pub fn trailing_space_width(bytes: &[u8]) -> usize {
    let len = bytes.len();
    let mut width = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            len == bytes.len(),
            1 <= width <= 4,
            forall |n: int| 1 <= n < width && n <= bytes.len() ==>
                !#[trigger] unicode_space(bytes@.skip(bytes.len() - n)),
        decreases 4 - width
    ))]
    while width <= 3 && width <= len {
        let (_, suffix) = bytes.split_at(len - width);
        let leading = leading_space_width(suffix);
        #[cfg(verus_keep_ghost)]
        include!("status_suffix_width_spec.rs");
        if leading == width {
            return width;
        }
        width += 1;
    }
    0
}

// Rule — Preserve the range after removing only leading and trailing Unicode whitespace.
#[cfg_attr(verus_keep_ghost, verus_spec(bounds => ensures trimmed_range(bytes@, bounds)))]
pub fn trim_range(bytes: &[u8]) -> (usize, usize) {
    let mut start = 0;
    let mut width = leading_space_width(bytes.split_at(start).1);
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start <= bytes.len(), dropped_prefix(bytes@, start as int),
            leading_space(bytes@.skip(start as int), width),
        decreases bytes.len() - start
    ))]
    while width != 0 {
        #[cfg(verus_keep_ghost)]
        include!("status_trim_prefix_spec.rs");
        start += width;
        width = leading_space_width(bytes.split_at(start).1);
    }

    let rest = bytes.split_at(start).1;
    let mut end = rest.len();
    let mut width = trailing_space_width(rest.split_at(end).0);
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            end <= rest.len(),
            dropped_prefix(bytes@, start as int),
            dropped_suffix(rest@, end as int),
            leading_space(bytes@.skip(start as int), 0),
            rest@ =~= bytes@.skip(start as int),
            trailing_space(rest@.take(end as int), width),
        decreases end
    ))]
    while width != 0 {
        #[cfg(verus_keep_ghost)]
        include!("status_trim_suffix_spec.rs");
        end -= width;
        width = trailing_space_width(rest.split_at(end).0);
    }
    (start, start + end)
}

// Rule — Bind the earliest matching field, its first line, and its trimmed value to the original input.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures status_value_range(status@, prefix@, result)))]
pub fn value_range(status: &[u8], prefix: &[u8]) -> Option<(usize, usize)> {
    let offset = first_status_field(status, prefix)?;
    #[cfg(verus_keep_ghost)]
    include!("status_field_start_spec.rs");
    let start = offset + prefix.len();
    let value = status.split_at(start).1;
    let end = status_line_end(value);
    let (low, high) = trim_range(value.split_at(end).0);
    #[cfg(verus_keep_ghost)]
    include!("status_field_end_spec.rs");
    Some((start + low, start + high))
}

// Rule — Select the RSS field from the actual status input using the exact procfs name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rss_range_rule(status.spec_bytes(), result)))]
pub fn rss_range(status: &str) -> Option<(usize, usize)> {
    value_range(status.as_bytes(), b"VmRSS:")
}

// Rule — Borrow the exact selected and trimmed RSS bytes from the original status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rss_value_rule(status.spec_bytes(), result)))]
pub fn rss_value(status: &str) -> Option<&[u8]> {
    let (start, end) = rss_range(status)?;
    let (_, suffix) = status.as_bytes().split_at(start);
    Some(suffix.split_at(end - start).0)
}
