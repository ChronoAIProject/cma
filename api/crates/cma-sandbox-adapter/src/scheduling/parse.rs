//! Scheduler summary and clause normalization over Unicode scalar values.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("parse_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SummarySpans {
    pub _preemption: Option<usize>,
    pub _colon: Option<usize>,
    pub clauses: Vec<(usize, usize)>,
}

// Rule — Return all and only consecutive scheduler clauses in the selected summary span.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scheduler_spans_rule(chars@, result._preemption, result._colon, result.clauses@), span_bounds(chars@, result.clauses@)))]
pub fn summary_spans(chars: &[char]) -> SummarySpans {
    let preemption = read_chars(". preemption:");
    let separator = read_chars(": ");
    let header = read_chars(" nodes are available");
    let marker = first_marker(chars, &preemption);
    let end = match marker {
        Some(index) => index,
        None => chars.len(),
    };
    let summary = chars.get(0..end).unwrap();
    let colon = first_marker(summary, &separator);
    let start = match colon {
        Some(index)
            if index >= header.len() && matches_chars(summary, index - header.len(), &header) =>
        {
            index + separator.len()
        }
        _ => 0,
    };
    let mut spans = Vec::new();
    let mut clause_start = start;
    let mut index = start;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            preemption@ == ". preemption:"@,
            separator@ == ": "@,
            header@ == " nodes are available"@,
            first_marker_rule(chars@, preemption@, marker),
            first_marker_rule(chars@.take(end as int), separator@, colon),
            (match marker { Some(pos) => pos as int, None => chars@.len() as int }) == end as int,
            start as int == summary_header_end(chars@.take(end as int), colon),
            start <= clause_start <= index <= end <= chars.len(),
            no_comma(chars@, clause_start as int, index as int),
            complete_spans_prefix(chars@, start as int, clause_start as int, spans@),
        decreases end - index
    ))]
    while index < end {
        if chars[index] == ',' {
            spans.push((clause_start, index));
            clause_start = index + 1;
        }
        index += 1;
    }
    spans.push((clause_start, end));
    SummarySpans {
        _preemption: marker,
        _colon: colon,
        clauses: spans,
    }
}

// Rule — Preserve all Unicode scalar characters in the input string, in order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scheduler_chars_rule(text@, result@)))]
pub fn read_chars(text: &str) -> Vec<char> {
    let mut chars = text.chars();
    let mut result = Vec::new();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            result@ + vstd::std_specs::iter::IteratorSpec::remaining(&chars) =~= text@,
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&chars).len()
    ))]
    loop {
        let Some(ch) = chars.next() else {
            return result;
        };
        result.push(ch);
    }
}

// Rule — Match every scalar of the marker at the given position when it fits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == chars_match_at(text@, offset as int, marker@)))]
pub fn matches_chars(text: &[char], offset: usize, marker: &[char]) -> bool {
    if offset > text.len() || marker.len() > text.len() - offset {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            offset <= text.len(),
            marker.len() <= text.len() - offset,
            index <= marker.len(),
            chars_agree(text@, offset as int, marker@, index as int),
        decreases marker.len() - index
    ))]
    for index in 0..marker.len() {
        if text[offset + index] != marker[index] {
            return false;
        }
    }
    true
}

// Rule — Return the first full occurrence of a marker, or None if absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_marker_rule(text@, marker@, result)))]
pub fn first_marker(text: &[char], marker: &[char]) -> Option<usize> {
    if marker.len() > text.len() {
        return None;
    }
    let mut index = 0;
    let last = text.len() - marker.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            last == text.len() - marker.len(),
            index <= last,
            no_marker_before(text@, marker@, index as int),
        decreases last - index
    ))]
    loop {
        if matches_chars(text, index, marker) {
            return Some(index);
        }
        if index == last {
            return None;
        }
        index += 1;
    }
}

// Rule — Trim Unicode whitespace, discard an ASCII count prefix, and remove trailing dots.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures normalized_clause_rule(clause@, result@)))]
pub fn normalized_clause(clause: &[char]) -> String {
    let left = trim_left(clause, 0, clause.len());
    let right = trim_right(clause, left, clause.len());
    let count = digit_end(clause, left, right);
    let content = if count < right && clause[count] == ' ' {
        trim_left(clause, count + 1, right)
    } else {
        left
    };
    let finish = dot_end(clause, content, right);
    let mut reason = String::new();
    let mut index = content;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            content <= index <= finish <= clause.len(),
            reason@ =~= clause@.subrange(content as int, index as int),
        decreases finish - index
    ))]
    while index < finish {
        reason.push(clause[index]);
        index += 1;
    }
    reason
}

// Rule — Locate the first non-whitespace scalar or the end of the supplied span.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires start <= end <= clause.len(),
    ensures trim_left_rule(clause@, start as int, end as int, result as int),
        forall |other: int| trim_left_rule(clause@, start as int, end as int, other)
            ==> other == result as int,
))]
pub fn trim_left(clause: &[char], start: usize, end: usize) -> usize {
    let mut index = start;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            start <= index <= end <= clause.len(),
            whitespace_range(clause@, start as int, index as int),
        decreases end - index
    ))]
    while index < end && clause[index].is_whitespace() {
        index += 1;
    }
    index
}

// Rule — Locate the end immediately after the last non-whitespace scalar in the span.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires start <= end <= clause.len(),
    ensures trim_right_rule(clause@, start as int, end as int, result as int),
        forall |other: int| trim_right_rule(clause@, start as int, end as int, other)
            ==> other == result as int,
))]
pub fn trim_right(clause: &[char], start: usize, end: usize) -> usize {
    let mut index = end;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            start <= index <= end <= clause.len(),
            whitespace_range(clause@, index as int, end as int),
        decreases index - start
    ))]
    while start < index && clause[index - 1].is_whitespace() {
        index -= 1;
    }
    index
}

// Rule — Locate the first non-ASCII-digit scalar or the end of the supplied span.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires start <= end <= clause.len(),
    ensures digit_end_rule(clause@, start as int, end as int, result as int),
        forall |other: int| digit_end_rule(clause@, start as int, end as int, other)
            ==> other == result as int,
))]
pub fn digit_end(clause: &[char], start: usize, end: usize) -> usize {
    let mut index = start;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            start <= index <= end <= clause.len(),
            ascii_digit_range(clause@, start as int, index as int),
        decreases end - index
    ))]
    while index < end && clause[index].is_ascii_digit() {
        index += 1;
    }
    index
}

// Rule — Locate the end before a trailing run of dots, preserving all earlier scalars.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires start <= end <= clause.len(),
    ensures dot_end_rule(clause@, start as int, end as int, result as int),
        forall |other: int| dot_end_rule(clause@, start as int, end as int, other)
            ==> other == result as int,
))]
pub fn dot_end(clause: &[char], start: usize, end: usize) -> usize {
    let mut index = end;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            start <= index <= end <= clause.len(),
            trailing_dots(clause@, index as int, end as int),
        decreases index - start
    ))]
    while start < index && clause[index - 1] == '.' {
        index -= 1;
    }
    index
}
