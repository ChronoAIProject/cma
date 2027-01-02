#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("edges_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
enum Edge {
    Blank,
    Decoration,
    Hash,
}

#[cfg_attr(verus_keep_ghost, verus_spec(remove => ensures remove == title_decoration(scalar)))]
pub(super) fn decoration(scalar: char) -> bool {
    matches!(
        scalar,
        '\u{2022}'
            | '\u{25aa}'
            | '\u{25ab}'
            | '\u{25c6}'
            | '\u{25c7}'
            | '\u{2605}'
            | '\u{2606}'
            | '\u{2726}'
            | '\u{2727}'
            | '\u{2728}'
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(remove => ensures remove == edge_test(mode)(scalar)))]
fn selected(mode: Edge, scalar: char) -> bool {
    match mode {
        Edge::Blank => scalar.is_whitespace(),
        Edge::Decoration => decoration(scalar),
        Edge::Hash => scalar == '#',
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(index => requires
    start <= end <= chars.len(),
    ensures start <= index <= end,
    chars@.subrange(index as int, end as int) ==
        strip_start(chars@.subrange(start as int, end as int), edge_test(mode)),
))]
fn scan_start(chars: &[char], start: usize, end: usize, mode: Edge) -> usize {
    let mut index = start;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start <= index <= end <= chars.len(),
        strip_start(chars@.subrange(index as int, end as int), edge_test(mode))
            == strip_start(chars@.subrange(start as int, end as int), edge_test(mode)),
        decreases end - index,
    ))]
    while index < end {
        if !selected(mode, chars[index]) {
            #[cfg(verus_keep_ghost)]
            proof! {
                reveal_with_fuel(strip_start, 2);
                assert(chars@.subrange(index as int, end as int).first() == chars@[index as int]);
            }
            return index;
        }
        #[cfg(verus_keep_ghost)]
        proof! {
            reveal_with_fuel(strip_start, 2);
            assert(chars@.subrange(index as int, end as int).first() == chars@[index as int]);
            assert(chars@.subrange(index as int, end as int).drop_first()
                =~= chars@.subrange(index as int + 1, end as int));
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! { reveal_with_fuel(strip_start, 1); }
    index
}

#[cfg_attr(verus_keep_ghost, verus_spec(index => requires
    start <= end <= chars.len(),
    ensures start <= index <= end,
    chars@.subrange(start as int, index as int) ==
        strip_end(chars@.subrange(start as int, end as int), edge_test(mode)),
))]
fn scan_end(chars: &[char], start: usize, end: usize, mode: Edge) -> usize {
    let mut index = end;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start <= index <= end <= chars.len(),
        strip_end(chars@.subrange(start as int, index as int), edge_test(mode))
            == strip_end(chars@.subrange(start as int, end as int), edge_test(mode)),
        decreases index - start,
    ))]
    while index > start {
        if !selected(mode, chars[index - 1]) {
            #[cfg(verus_keep_ghost)]
            proof! {
                reveal_with_fuel(strip_end, 2);
                assert(chars@.subrange(start as int, index as int).last() == chars@[index - 1]);
            }
            return index;
        }
        #[cfg(verus_keep_ghost)]
        proof! {
            reveal_with_fuel(strip_end, 2);
            assert(chars@.subrange(start as int, index as int).last() == chars@[index - 1]);
            assert(chars@.subrange(start as int, index as int).drop_last()
                =~= chars@.subrange(start as int, index as int - 1));
        }
        index -= 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! { reveal_with_fuel(strip_end, 1); }
    index
}

#[cfg_attr(verus_keep_ghost, verus_spec(answer => requires start <= end <= chars.len(),
    ensures start <= answer.0 <= answer.1 <= end,
    chars@.subrange(answer.0 as int, answer.1 as int)
        == title_trim(chars@.subrange(start as int, end as int), decorations),
))]
pub(super) fn boundary(
    chars: &[char],
    start: usize,
    end: usize,
    decorations: bool,
) -> (usize, usize) {
    let mode = if decorations { Edge::Decoration } else { Edge::Blank };
    let start = scan_start(chars, start, end, mode);
    (start, scan_end(chars, start, end, mode))
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures valid == marker(scalar)))]
fn markdown_marker(scalar: char) -> bool {
    matches!(scalar, '>' | '-' | '+' | '*' | '\u{2022}' | '\u{25aa}')
}

#[cfg_attr(verus_keep_ghost, verus_spec(answer => requires start <= end <= chars.len(),
    ensures start <= answer.0 <= answer.1 <= end,
    chars@.subrange(answer.0 as int, answer.1 as int)
        == markdown_start_text(chars@.subrange(start as int, end as int)),
))]
pub(super) fn markdown_start(chars: &[char], start: usize, end: usize) -> (usize, usize) {
    let (start, end) = boundary(chars, start, end, false);
    let hashes = scan_start(chars, start, end, Edge::Hash);
    #[cfg(verus_keep_ghost)]
    proof! {
        let text = chars@.subrange(start as int, end as int);
        let rest = chars@.subrange(hashes as int, end as int);
        assert(text.len() == end - start);
        assert(rest.len() == end - hashes);
        if hashes < end {
            assert(rest.first() == chars@[hashes as int]);
        }
        if end - start >= 2 {
            assert(text[0] == chars@[start as int] && text[1] == chars@[start as int + 1]);
        }
    }
    if hashes > start && hashes - start <= 6 && hashes < end && chars[hashes].is_whitespace() {
        return (scan_start(chars, hashes, end, Edge::Blank), end);
    }
    if end - start >= 2 && markdown_marker(chars[start]) && chars[start + 1].is_whitespace() {
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(chars@.subrange(start as int, end as int).drop_first()
                =~= chars@.subrange(start as int + 1, end as int));
        }
        return (scan_start(chars, start + 1, end, Edge::Blank), end);
    }
    (start, end)
}

#[cfg_attr(verus_keep_ghost, verus_spec(answer => requires start <= end <= chars.len(),
    ensures start <= answer.0 <= answer.1 <= end,
    chars@.subrange(answer.0 as int, answer.1 as int)
        == markdown_end_text(chars@.subrange(start as int, end as int)),
))]
pub(super) fn markdown_end(chars: &[char], start: usize, end: usize) -> (usize, usize) {
    let (start, end) = boundary(chars, start, end, false);
    let hashes = scan_end(chars, start, end, Edge::Hash);
    #[cfg(verus_keep_ghost)]
    proof! {
        let text = chars@.subrange(start as int, end as int);
        let rest = chars@.subrange(start as int, hashes as int);
        assert(text.len() == end - start);
        assert(rest.len() == hashes - start);
        if hashes > start {
            assert(rest.last() == chars@[hashes as int - 1]);
        }
    }
    if hashes < end && hashes > start && chars[hashes - 1].is_whitespace() {
        (start, scan_end(chars, start, hashes, Edge::Blank))
    } else {
        (start, end)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(pair => ensures pair == wrapper_pair(first, last)))]
fn is_wrapper_pair(first: char, last: char) -> bool {
    matches!(
        (first, last),
        ('"', '"')
            | ('\'', '\'')
            | ('`', '`')
            | ('*', '*')
            | ('_', '_')
            | ('~', '~')
            | ('=', '=')
            | ('|', '|')
            | ('[', ']')
            | ('(', ')')
            | ('{', '}')
            | ('\u{201c}', '\u{201d}')
            | ('\u{2018}', '\u{2019}')
            | ('\u{00ab}', '\u{00bb}')
            | ('\u{2039}', '\u{203a}')
            | ('\u{3010}', '\u{3011}')
            | ('\u{300c}', '\u{300d}')
            | ('\u{300e}', '\u{300f}')
            | ('\u{2014}', '\u{2014}')
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(answer => requires start <= end <= chars.len(),
    ensures start <= answer.0 <= answer.1 <= end,
    chars@.subrange(answer.0 as int, answer.1 as int)
        == wrapper_text(chars@.subrange(start as int, end as int)),
))]
pub(super) fn wrapped(chars: &[char], start: usize, end: usize) -> (usize, usize) {
    if end - start >= 2 && is_wrapper_pair(chars[start], chars[end - 1]) {
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(chars@.subrange(start as int, end as int).subrange(1, end - start - 1)
                =~= chars@.subrange(start as int + 1, end as int - 1));
        }
        (start + 1, end - 1)
    } else {
        (start, end)
    }
}
