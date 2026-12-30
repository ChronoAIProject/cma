verus! {

pub open spec fn scheduler_chars_rule(source: Seq<char>, read: Seq<char>) -> bool {
    read == source
}

pub open spec fn chars_agree(text: Seq<char>, offset: int, marker: Seq<char>, count: int) -> bool {
    forall |i: int| #![trigger text[offset + i], marker[i]]
        0 <= i < count ==> text[offset + i] == marker[i]
}

pub open spec fn chars_match_at(text: Seq<char>, offset: int, marker: Seq<char>) -> bool {
    0 <= offset && offset + marker.len() <= text.len()
        && chars_agree(text, offset, marker, marker.len() as int)
}

pub open spec fn no_marker_before(text: Seq<char>, marker: Seq<char>, end: int) -> bool {
    forall |i: int| 0 <= i < end ==> !#[trigger] chars_match_at(text, i, marker)
}

pub open spec fn first_marker_rule(text: Seq<char>, marker: Seq<char>, found: Option<usize>) -> bool {
    match found {
        Some(index) => chars_match_at(text, index as int, marker)
            && no_marker_before(text, marker, index as int),
        None => no_marker_before(text, marker, text.len() as int + 1),
    }
}

// Exact Unicode White_Space, the property used by Rust string trimming.
pub open spec fn whitespace(ch: char) -> bool {
    let cp = ch as u32;
    ch == ' ' || 9 <= cp <= 13 || cp == 0x85 || cp == 0xa0 || cp == 0x1680
        || 0x2000 <= cp <= 0x200a || cp == 0x2028 || cp == 0x2029
        || cp == 0x202f || cp == 0x205f || cp == 0x3000
}

pub open spec fn whitespace_range(chars: Seq<char>, start: int, end: int) -> bool {
    forall |i: int| start <= i < end ==> whitespace(#[trigger] chars[i])
}

pub open spec fn trim_left_rule(chars: Seq<char>, start: int, end: int, result: int) -> bool {
    &&& start <= result <= end
    &&& whitespace_range(chars, start, result)
    &&& result == end || !whitespace(chars[result])
}

pub open spec fn trim_right_rule(chars: Seq<char>, start: int, end: int, result: int) -> bool {
    &&& start <= result <= end
    &&& whitespace_range(chars, result, end)
    &&& result == start || !whitespace(chars[result - 1])
}

pub open spec fn ascii_digit_range(chars: Seq<char>, start: int, end: int) -> bool {
    forall |i: int| start <= i < end ==> '0' <= #[trigger] chars[i] <= '9'
}

pub open spec fn digit_end_rule(chars: Seq<char>, start: int, end: int, result: int) -> bool {
    &&& start <= result <= end
    &&& ascii_digit_range(chars, start, result)
    &&& result == end || !( '0' <= chars[result] <= '9' )
}

pub open spec fn trailing_dots(chars: Seq<char>, start: int, end: int) -> bool {
    forall |i: int| start <= i < end ==> #[trigger] chars[i] == '.'
}

pub open spec fn dot_end_rule(chars: Seq<char>, start: int, end: int, result: int) -> bool {
    &&& start <= result <= end
    &&& trailing_dots(chars, result, end)
    &&& result == start || chars[result - 1] != '.'
}

pub open spec fn trim_left_expected(chars: Seq<char>, start: int, end: int) -> int {
    choose |index: int| trim_left_rule(chars, start, end, index)
}

pub open spec fn trim_right_expected(chars: Seq<char>, start: int, end: int) -> int {
    choose |index: int| trim_right_rule(chars, start, end, index)
}

pub open spec fn digit_end_expected(chars: Seq<char>, start: int, end: int) -> int {
    choose |index: int| digit_end_rule(chars, start, end, index)
}

pub open spec fn dot_end_expected(chars: Seq<char>, start: int, end: int) -> int {
    choose |index: int| dot_end_rule(chars, start, end, index)
}

pub open spec fn normalized_clause_text(clause: Seq<char>) -> Seq<char> {
    let left = trim_left_expected(clause, 0, clause.len() as int);
    let right = trim_right_expected(clause, left, clause.len() as int);
    let count = digit_end_expected(clause, left, right);
    let content = if count < right && clause[count] == ' ' {
        trim_left_expected(clause, count + 1, right)
    } else { left };
    clause.subrange(content, dot_end_expected(clause, content, right))
}

pub open spec fn normalized_clause_rule(clause: Seq<char>, reason: Seq<char>) -> bool {
    reason =~= normalized_clause_text(clause)
}

// First preemption marker ends the useful observation. Only an availability
// header before the first colon-space is omitted from the remaining summary.
pub open spec fn summary_header_end(summary: Seq<char>, colon: Option<usize>) -> int {
    let suffix = " nodes are available"@;
    match colon {
        Some(index) if chars_match_at(summary, index as int - suffix.len() as int, suffix) =>
            index as int + ": "@.len(),
        _ => 0,
    }
}

pub open spec fn summary_span_rule(
    chars: Seq<char>, start: int, end: int, marker: Option<usize>, colon: Option<usize>,
) -> bool {
    &&& 0 <= start <= end <= chars.len()
    &&& end == (match marker { Some(index) => index as int, None => chars.len() as int })
    &&& first_marker_rule(chars, ". preemption:"@, marker)
    &&& first_marker_rule(chars.take(end), ": "@, colon)
    &&& start == summary_header_end(chars.take(end), colon)
}

pub open spec fn no_comma(chars: Seq<char>, start: int, end: int) -> bool {
    forall |i: int| start <= i < end ==> #[trigger] chars[i] != ','
}

// Every completed span ends at a comma followed by the next span.
pub open spec fn complete_spans_prefix(
    chars: Seq<char>, start: int, next: int, spans: Seq<(usize, usize)>,
) -> bool {
    &&& if spans.len() == 0 { next == start } else {
        spans[0].0 as int == start && spans[spans.len() as int - 1].1 as int + 1 == next
    }
    &&& forall |i: int| 0 <= i < spans.len() ==> {
        let span = #[trigger] spans[i];
        &&& start <= span.0 <= span.1 < next
        &&& chars[span.1 as int] == ','
        &&& no_comma(chars, span.0 as int, span.1 as int)
    }
    &&& forall |i: int| #![trigger spans[i], spans[i + 1]]
        0 <= i && i + 1 < spans.len() ==> spans[i].1 as int + 1 == spans[i + 1].0 as int
}

pub open spec fn scheduler_spans_shape(
    chars: Seq<char>, marker: Option<usize>, colon: Option<usize>, spans: Seq<(usize, usize)>,
) -> bool {
    {
        let last = spans[spans.len() as int - 1];
        let start = spans[0].0 as int;
        let end = last.1 as int;
        &&& summary_span_rule(chars, start, end, marker, colon)
        &&& start <= last.0 <= last.1 <= chars.len()
        &&& complete_spans_prefix(chars, start, last.0 as int, spans.take(spans.len() as int - 1))
        &&& no_comma(chars, last.0 as int, end)
    }
}

pub open spec fn scheduler_spans_rule(
    chars: Seq<char>, marker: Option<usize>, colon: Option<usize>, spans: Seq<(usize, usize)>,
) -> bool {
    spans.len() > 0 && scheduler_spans_shape(chars, marker, colon, spans)
}

pub open spec fn span_bounds(chars: Seq<char>, spans: Seq<(usize, usize)>) -> bool {
    forall |i: int| 0 <= i < spans.len() ==> {
        let span = #[trigger] spans[i];
        span.0 <= span.1 <= chars.len()
    }
}

}
