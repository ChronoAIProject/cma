use super::rules::{first_heredoc_marker, heredoc_delimiter_bounds, heredoc_token_end};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("heredoc_spec.rs");

/// Width of a leading UTF-8 scalar in Unicode White_Space.
#[cfg_attr(verus_keep_ghost, verus_spec(width => ensures heredoc_space_width_rule(bytes@, width)))]
pub fn heredoc_space_width(bytes: &[u8]) -> usize {
    if bytes.is_empty() {
        return 0;
    }
    if matches!(bytes[0], b'\t'..=b'\r' | b' ') {
        return 1;
    }
    if bytes.len() < 2 {
        return 0;
    }
    if bytes[0] == 0xc2 && matches!(bytes[1], 0x85 | 0xa0) {
        return 2;
    }
    if bytes.len() < 3 {
        return 0;
    }
    if matches!(
        (bytes[0], bytes[1], bytes[2]),
        (0xe1, 0x9a, 0x80)
            | (0xe2, 0x80, 0x80..=0x8a | 0xa8 | 0xa9 | 0xaf)
            | (0xe2, 0x81, 0x9f)
            | (0xe3, 0x80, 0x80)
    ) {
        3
    } else {
        0
    }
}

/// Offset after the maximal run of Unicode leading whitespace.
#[cfg_attr(verus_keep_ghost, verus_spec(offset => ensures heredoc_space_end_rule(bytes@, offset)))]
pub fn heredoc_space_end(bytes: &[u8]) -> usize {
    let mut offset = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant offset <= bytes.len(),
            heredoc_trim_end(bytes@, offset as int) == heredoc_trim_end(bytes@, 0),
        decreases bytes.len() - offset,
    ))]
    loop {
        let tail = &bytes[offset..bytes.len()];
        let width = heredoc_space_width(tail);
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(tail@ =~= bytes@.skip(offset as int));
            reveal(heredoc_trim_end);
        }
        if width == 0 {
            return offset;
        }
        offset += width;
    }
}

/// Read the first declaration. Trim Unicode space before and after the optional tab-strip marker.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures heredoc_declaration_rule(line, result)))]
pub fn heredoc_declaration(line: &[u8]) -> Option<(&[u8], bool)> {
    let Some(marker) = first_heredoc_marker(line) else {
        return None;
    };
    let length = line.len();
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(heredoc_marker_rule(line, Some(marker)));
        assert(!heredoc_marker_rule(line, None));
        assert(marker as int + 2 <= length);
    }
    let after_marker = &line[marker + 2..length];
    let before_flag = heredoc_space_end(after_marker);
    let after_space = &after_marker[before_flag..after_marker.len()];
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(after_marker@ =~= line@.skip(marker as int + 2));
        assert(after_space@ =~= after_marker@.skip(heredoc_trim_end(after_marker@, 0)));
    }
    let strip_tabs = !after_space.is_empty() && after_space[0] == b'-';
    let declaration = if strip_tabs {
        let after_dash = &after_space[1..after_space.len()];
        let after_flag = heredoc_space_end(after_dash);
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(after_dash@ =~= after_space@.skip(1));
        }
        &after_dash[after_flag..after_dash.len()]
    } else {
        after_space
    };
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(strip_tabs == (after_space@.len() > 0 && after_space@[0] == b'-'));
        let post_flag = after_space@.skip(1);
        assert(declaration@ =~= if strip_tabs { post_flag.skip(heredoc_trim_end(post_flag, 0)) } else { after_space@ });
    }
    let end = heredoc_token_end(declaration);
    let token = &declaration[0..end];
    if end == 0 {
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(heredoc_declaration_tail_at(declaration@, strip_tabs, None, 0));
        }
        return None;
    }
    let (begin, last) = heredoc_delimiter_bounds(token);
    let delimiter = &token[begin..last];
    let result = Some((delimiter, strip_tabs));
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(token@ =~= declaration@.take(end as int));
        assert(delimiter@ =~= declaration@.subrange(begin as int, last as int));
        assert(heredoc_declaration_tail_at(declaration@, strip_tabs, result, end as int));
    }
    result
}
