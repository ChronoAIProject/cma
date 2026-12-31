use super::rules::{complete_heredoc_pair, heredoc_ascii_space, heredoc_marker_rule};

verus! {

pub open spec fn heredoc_space_prefix(bytes: Seq<u8>) -> int {
    if bytes.len() >= 1 && (9 <= bytes[0] <= 13 || bytes[0] == 32) {
        1
    } else if bytes.len() >= 2 && bytes[0] == 0xc2 && (bytes[1] == 0x85 || bytes[1] == 0xa0) {
        2
    } else if bytes.len() >= 3 && (
        bytes.take(3) =~= seq![0xe1u8, 0x9a, 0x80]
        || bytes[0] == 0xe2 && bytes[1] == 0x80
            && (0x80 <= bytes[2] <= 0x8a || bytes[2] == 0xa8 || bytes[2] == 0xa9 || bytes[2] == 0xaf)
        || bytes.take(3) =~= seq![0xe2u8, 0x81, 0x9f]
        || bytes.take(3) =~= seq![0xe3u8, 0x80, 0x80]
    ) {
        3
    } else {
        0
    }
}

pub open spec fn heredoc_space_width_rule(bytes: Seq<u8>, width: usize) -> bool {
    width == heredoc_space_prefix(bytes) && width <= bytes.len()
}

pub open spec fn heredoc_trim_end(bytes: Seq<u8>, index: int) -> int
    decreases bytes.len() - index,
{
    let width = heredoc_space_prefix(bytes.skip(index));
    if 0 <= index < bytes.len() && 0 < width <= bytes.len() - index {
        heredoc_trim_end(bytes, index + width)
    } else {
        index
    }
}

pub open spec fn heredoc_space_end_rule(bytes: Seq<u8>, offset: usize) -> bool {
    offset <= bytes.len() && offset == heredoc_trim_end(bytes, 0)
}

pub open spec fn heredoc_declaration_tail_at(
    bytes: Seq<u8>, strip_tabs: bool, result: Option<(&[u8], bool)>, end: int,
) -> bool {
    0 <= end <= bytes.len()
        && (end < bytes.len() ==> heredoc_ascii_space(bytes[end]))
        && (forall|i: int| 0 <= i < end ==> !heredoc_ascii_space(#[trigger] bytes[i]))
        && if end == 0 {
            result is None
        } else {
            let quoted = 2 <= end && (bytes[0] == b'\'' || bytes[0] == b'"') && bytes[0] == bytes[end - 1];
            &&& result is Some
            &&& (result->0).1 == strip_tabs
            &&& (result->0).0@ == (if quoted { bytes.subrange(1, end - 1) } else { bytes.take(end) })
        }
}

pub open spec fn heredoc_declaration_tail(bytes: Seq<u8>, strip_tabs: bool, result: Option<(&[u8], bool)>) -> bool {
    exists|end: int| #[trigger] heredoc_declaration_tail_at(bytes, strip_tabs, result, end)
}

pub open spec fn heredoc_declaration_rule(line: &[u8], result: Option<(&[u8], bool)>) -> bool {
    if heredoc_marker_rule(line, None) {
        result is None
    } else {
        exists|marker: usize| #[trigger] heredoc_marker_rule(line, Some(marker)) && {
            let after_marker = line@.skip(marker as int + 2);
            let raw = after_marker.skip(heredoc_trim_end(after_marker, 0));
            let strip_tabs = raw.len() > 0 && raw[0] == b'-';
            let after_dash = raw.skip(1);
            let tail = if strip_tabs { after_dash.skip(heredoc_trim_end(after_dash, 0)) } else { raw };
            heredoc_declaration_tail(tail, strip_tabs, result)
        }
    }
}


pub open spec fn heredoc_line_at(command: Seq<u8>, line: Seq<u8>, rest: Seq<u8>, split: int) -> bool {
    &&& 0 <= split <= command.len()
    &&& forall|i: int| 0 <= i < split ==> #[trigger] command[i] != b'\n'
    &&& if split < command.len() {
        let crlf = split > 0 && command[split - 1] == b'\r';
        &&& command[split] == b'\n'
        &&& line == command.take(if crlf { split - 1 } else { split })
        &&& rest == command.skip(split + 1)
    } else {
        line == command && rest.len() == 0
    }
}

pub open spec fn heredoc_line_rule(command: Seq<u8>, line: Seq<u8>, rest: Seq<u8>) -> bool {
    exists|split: int| #[trigger] heredoc_line_at(command, line, rest, split)
}

pub open spec fn heredoc_projection_step(command: Seq<u8>, line: HeredocLine<'_>, start: int, end: int) -> bool {
    &&& 0 <= start < end <= command.len()
    &&& heredoc_line_rule(command.skip(start), line.text@, command.skip(end))
    &&& heredoc_declaration_rule(line.text, line.declaration)
}

pub open spec fn heredoc_projection(
    command: Seq<u8>, lines: Seq<HeredocLine<'_>>, starts: Seq<int>, rest: Seq<u8>,
) -> bool {
    &&& starts.len() == lines.len() + 1
    &&& starts.first() == 0
    &&& 0 <= starts.last() <= command.len()
    &&& rest == command.skip(starts.last())
    &&& forall|i: int| 0 <= i < lines.len()
        ==> #[trigger] heredoc_projection_step(command, lines[i], starts[i], starts[i + 1])
}

pub open spec fn heredoc_command_at(
    command: Seq<u8>, lines: Seq<HeredocLine<'_>>, starts: Seq<int>, result: bool,
) -> bool {
    &&& heredoc_projection(command, lines, starts, Seq::<u8>::empty())
    &&& (result <==> exists|start: int, end: int|
        0 <= start < end < lines.len() && #[trigger] complete_heredoc_pair(lines, start, end))
}

pub open spec fn heredoc_command_rule(command: Seq<u8>, result: bool) -> bool {
    if command.len() == 0 {
        !result
    } else {
        exists|lines: Seq<HeredocLine<'_>>, starts: Seq<int>|
            #[trigger] heredoc_command_at(command, lines, starts, result)
    }
}

} // verus!
