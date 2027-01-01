use super::rules::{
    contains_heredoc_pair, first_heredoc_marker, heredoc_delimiter_bounds, heredoc_token_end, HeredocLine,
};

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
        ::vstd::prelude::proof! {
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
    ::vstd::prelude::proof! {
        assert(heredoc_marker_rule(line, Some(marker)));
        assert(!heredoc_marker_rule(line, None));
        assert(marker as int + 2 <= length);
    }
    let after_marker = &line[marker + 2..length];
    let before_flag = heredoc_space_end(after_marker);
    let after_space = &after_marker[before_flag..after_marker.len()];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(after_marker@ =~= line@.skip(marker as int + 2));
        assert(after_space@ =~= after_marker@.skip(heredoc_trim_end(after_marker@, 0)));
    }
    let strip_tabs = !after_space.is_empty() && after_space[0] == b'-';
    let declaration = if strip_tabs {
        let after_dash = &after_space[1..after_space.len()];
        let after_flag = heredoc_space_end(after_dash);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(after_dash@ =~= after_space@.skip(1));
        }
        &after_dash[after_flag..after_dash.len()]
    } else {
        after_space
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(strip_tabs == (after_space@.len() > 0 && after_space@[0] == b'-'));
        let post_flag = after_space@.skip(1);
        assert(declaration@ =~= if strip_tabs { post_flag.skip(heredoc_trim_end(post_flag, 0)) } else { after_space@ });
    }
    let end = heredoc_token_end(declaration);
    let token = &declaration[0..end];
    if end == 0 {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(heredoc_declaration_tail_at(declaration@, strip_tabs, None, 0));
        }
        return None;
    }
    let (begin, last) = heredoc_delimiter_bounds(token);
    let delimiter = &token[begin..last];
    let result = Some((delimiter, strip_tabs));
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(token@ =~= declaration@.take(end as int));
        assert(delimiter@ =~= declaration@.subrange(begin as int, last as int));
        assert(heredoc_declaration_tail_at(declaration@, strip_tabs, result, end as int));
    }
    result
}

/// Split the first line at LF, dropping a CR only when paired with that LF.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures heredoc_line_rule(command@, result.0@, result.1@)))]
pub fn next_heredoc_line(command: &[u8]) -> (&[u8], &[u8]) {
    let mut split = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant split <= command.len(),
            forall|i: int| 0 <= i < split ==> #[trigger] command@[i] != b'\n',
        decreases command.len() - split,
    ))]
    while split < command.len() && command[split] != b'\n' {
        split += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(split < command@.len() ==> command@[split as int] == b'\n');
    }
    let next = if split < command.len() { split + 1 } else { split };
    let end = if split < command.len() && split > 0 && command[split - 1] == b'\r' {
        split - 1
    } else {
        split
    };
    let line = &command[0..end];
    let rest = &command[next..command.len()];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(line@ =~= command@.take(end as int));
        assert(rest@ =~= command@.skip(next as int));
        if split == command@.len() {
            assert(command@.take(end as int) =~= command@);
            assert(rest@.len() == 0);
        } else {
            assert(end == if split > 0 && command@[split as int - 1] == b'\r' { split as int - 1 } else { split as int });
        }
        assert(heredoc_line_at(command@, line@, rest@, split as int));
    }
    (line, rest)
}

/// Test the original lines for a declaration followed by its exact terminator.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures heredoc_command_rule(command@, result)))]
pub fn contains_complete_heredoc(command: &[u8]) -> bool {
    if command.is_empty() {
        return false;
    }
    let mut rest = command;
    let mut lines = Vec::new();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost mut starts = seq![0int]; }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(command@.skip(0) =~= command@);
        assert(heredoc_projection(command@, lines@, starts, rest@));
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant heredoc_projection(command@, lines@, starts, rest@),
        decreases rest.len(),
    ))]
    while !rest.is_empty() {
        let (line, next) = next_heredoc_line(rest);
        let declaration = heredoc_declaration(line);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost previous = lines@; }
        lines.push(HeredocLine { text: line, declaration });
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let before = starts;
            let start = starts.last();
            let end = command@.len() as int - next@.len() as int;
            assert(heredoc_line_rule(rest@, line@, next@));
            assert(0 <= start <= command@.len());
            assert(rest@ =~= command@.skip(start));
            let split = choose|split: int| #[trigger] heredoc_line_at(rest@, line@, next@, split);
            assert(heredoc_line_at(rest@, line@, next@, split));
            if split < rest@.len() {
                assert(end == start + split + 1);
                assert(next@ =~= rest@.skip(split + 1));
            } else {
                assert(end == command@.len());
            }
            assert(next@ =~= command@.skip(end));
            assert(start < end <= command@.len());
            assert(heredoc_line_at(command@.skip(start), line@, command@.skip(end), split));
            assert(heredoc_projection_step(command@, HeredocLine { text: line, declaration }, start, end));
            starts = starts.push(end);
            assert forall|i: int| 0 <= i < lines@.len()
                implies #[trigger] heredoc_projection_step(command@, lines@[i], starts[i], starts[i + 1]) by {
                if i < previous.len() {
                    assert(starts[i] == before[i] && starts[i + 1] == before[i + 1]);
                    assert(lines@[i] == previous[i]);
                    assert(heredoc_projection_step(command@, previous[i], before[i], before[i + 1]));
                } else {
                    assert(i == previous.len());
                    assert(lines@[i].text == line && lines@[i].declaration == declaration);
                    assert(starts[i] == start && starts[i + 1] == end);
                    assert(heredoc_projection_step(command@, lines@[i], start, end));
                }
            }
        }
        rest = next;
    }
    let result = contains_heredoc_pair(&lines);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(rest@ =~= Seq::<u8>::empty());
        assert(heredoc_projection(command@, lines@, starts, Seq::empty()));
        assert(heredoc_command_at(command@, lines@, starts, result));
    }
    result
}
