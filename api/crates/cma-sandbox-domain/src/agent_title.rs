//! Canonical display titles over Unicode scalars.

#[doc(hidden)]
pub mod edges;
use edges::{boundary, decoration, markdown_end, markdown_start, wrapped};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_title_spec.rs");

/// Maximum number of Unicode scalars retained in a full display title.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const AGENT_TITLE_SCALARS: usize = 64;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TitleAdmission {
    Empty,
    TooLong,
    ContainsControl,
    CheckCanonical,
}

#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures title_admission_result(value@, answer)))]
fn title_admission(value: &str) -> TitleAdmission {
    if value.chars().next().is_none() {
        return TitleAdmission::Empty;
    }
    if value.chars().count() > AGENT_TITLE_SCALARS {
        return TitleAdmission::TooLong;
    }
    if value.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(control: bool => ensures control == title_control(scalar)))]
        |scalar: char| matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}'),
    ) {
        return TitleAdmission::ContainsControl;
    }
    TitleAdmission::CheckCanonical
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures title_canonical_result(value@, cleaned, equal)))]
fn title_canonical(value: &str, cleaned: Option<String>) -> bool {
    matches!(cleaned, Some(cleaned) if cleaned.as_str() == value)
}

// Keep the exact first line, discarding controls from that line only.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures answer@ == first_title_line(value@)))]
fn title_line(value: &str) -> Vec<char> {
    let mut chars = value.chars();
    let mut line = Vec::new();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant line@ + first_title_line(chars.remaining()) == first_title_line(value@),
        decreases chars.remaining().len(),
    ))]
    loop {
        #[cfg(verus_keep_ghost)]
        proof_decl! {
            let ghost remaining = chars.remaining();
            let ghost previous = line@;
        }
        let Some(scalar) = chars.next() else {
            #[cfg(verus_keep_ghost)]
            proof! {
                reveal_with_fuel(first_title_line, 1);
                assert(remaining.len() == 0);
            }
            return line;
        };
        #[cfg(verus_keep_ghost)]
        proof! {
            reveal_with_fuel(first_title_line, 2);
            assert(remaining.drop_first() =~= chars.remaining());
        }
        if matches!(scalar, '\r' | '\n') {
            return line;
        }
        if !matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}') {
            line.push(scalar);
        }
        #[cfg(verus_keep_ghost)]
        proof! {
            let rest = first_title_line(chars.remaining());
            if !title_control(scalar) {
                assert(previous.push(scalar) + rest =~= previous + (seq![scalar] + rest));
            }
            assert(line@ + rest =~= first_title_line(value@));
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(visible => requires
    start <= end <= chars.len(),
    ensures visible == title_has_content(chars@.subrange(start as int, end as int)),
))]
fn has_content(chars: &[char], start: usize, end: usize) -> bool {
    let mut index = start;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start <= index <= end <= chars.len(),
        forall |i: int| start <= i < index ==> ornament(#[trigger] chars@[i]),
        decreases end - index,
    ))]
    while index < end {
        let scalar = chars[index];
        if !scalar.is_whitespace()
            && !decoration(scalar)
            && !matches!(scalar, '#' | '*' | '_' | '~' | '=' | '|' | '>' | '`' | '"' | '\'')
        {
            #[cfg(verus_keep_ghost)]
            proof! { let text = chars@.subrange(start as int, end as int);
                let i = index as int - start as int;
                assert(0 <= i < text.len());
                assert(text[i] == scalar);
                assert(!ornament(text[i]));
                assert(title_has_content(text)); }
            return true;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        let text = chars@.subrange(start as int, end as int);
        assert forall |i: int| 0 <= i < text.len() implies ornament(#[trigger] text[i]) by {
            assert(text[i] == chars@[start as int + i]);
        };
    }
    false
}

// A pass never expands a range. Every change therefore removes at least one scalar.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => requires
    start <= end <= chars.len(),
    ensures start <= answer.0 <= answer.1 <= end,
    chars@.subrange(answer.0 as int, answer.1 as int) ==
        title_cleanup_pass(chars@.subrange(start as int, end as int)),
))]
fn cleanup_pass(chars: &[char], start: usize, end: usize) -> (usize, usize) {
    let (start, end) = markdown_start(chars, start, end);
    let (start, end) = markdown_end(chars, start, end);
    let (start, end) = wrapped(chars, start, end);
    let (start, end) = boundary(chars, start, end, false);
    let (start, end) = boundary(chars, start, end, true);
    boundary(chars, start, end, false)
}

// Rule — Normalize the first line to a fixed point of the original Markdown, wrapper and decoration order, then bound Unicode scalars and reject ornament-only results.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures sanitized_title_result(value@, limit, answer)))]
pub fn sanitized_title(value: &str, limit: usize) -> Option<String> {
    let line = title_line(value);
    let chars = line.as_slice();
    let (mut start, mut end) = boundary(chars, 0, chars.len(), false);
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(chars@.subrange(0, chars.len() as int) =~= chars@);
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start <= end <= chars.len(),
        chars@ == first_title_line(value@),
        title_stable(chars@.subrange(start as int, end as int))
            == title_stable(title_trim(first_title_line(value@), false)),
        ensures start <= end <= chars.len(),
        title_stable(title_trim(first_title_line(value@), false))
            == chars@.subrange(start as int, end as int),
        decreases end - start,
    ))]
    loop {
        let (next_start, next_end) = cleanup_pass(chars, start, end);
        #[cfg(verus_keep_ghost)]
        proof! {
            let current = chars@.subrange(start as int, end as int);
            let next = chars@.subrange(next_start as int, next_end as int);
            assert(next == title_cleanup_pass(current));
            reveal_with_fuel(title_stable, 2);
            if next_start == start && next_end == end {
                assert(next == current);
                assert(title_stable(current) == current);
            } else {
                assert(next.len() < current.len());
                assert(title_stable(current) == title_stable(next));
            }
        }
        if (next_start, next_end) == (start, end) {
            break;
        }
        start = next_start;
        end = next_end;
    }
    if !has_content(chars, start, end) {
        return None;
    }
    #[cfg(verus_keep_ghost)]
    proof_decl! { let ghost stable = chars@.subrange(start as int, end as int); }
    let count = if limit < end - start { limit } else { end - start };
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(stable.take(count as int) =~= chars@.subrange(start as int, start as int + count as int));
    }
    let (start, end) = boundary(chars, start, start + count, false);
    let (start, end) = boundary(chars, start, end, true);
    let (start, end) = boundary(chars, start, end, false);
    #[cfg(verus_keep_ghost)]
    proof! {
        let bounded = title_trim(title_trim(title_trim(stable.take(count as int), false), true), false);
        assert(bounded == chars@.subrange(start as int, end as int));
    }
    if !has_content(chars, start, end) {
        return None;
    }
    let mut result = String::new();
    let mut index = start;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start <= index <= end <= chars.len(),
        result@ == chars@.subrange(start as int, index as int),
        decreases end - index,
    ))]
    while index < end {
        result.push(chars[index]);
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(chars@.subrange(start as int, index as int).push(chars@[index as int])
                =~= chars@.subrange(start as int, index as int + 1));
        }
        index += 1;
    }
    Some(result)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleRejection {
    Empty,
    TooLong,
    ContainsControl,
    NotSanitized,
}

// Rule — Validate the original title in refusal order, then require that cleanup returns exactly that title.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures validate_agent_title_result(value@, answer)))]
pub fn validate_agent_title(value: &str) -> Result<(), TitleRejection> {
    match title_admission(value) {
        TitleAdmission::Empty => Err(TitleRejection::Empty),
        TitleAdmission::TooLong => Err(TitleRejection::TooLong),
        TitleAdmission::ContainsControl => Err(TitleRejection::ContainsControl),
        TitleAdmission::CheckCanonical => {
            let cleaned = sanitized_title(value, AGENT_TITLE_SCALARS);
            if title_canonical(value, cleaned) {
                Ok(())
            } else {
                Err(TitleRejection::NotSanitized)
            }
        }
    }
}

// Rule — Clean a title with the full scalar bound and return that exact value only if it passes canonical validation.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures sanitize_agent_title_result(value@, answer)))]
pub fn sanitize_agent_title(value: &str) -> Option<String> {
    let cleaned = sanitized_title(value, AGENT_TITLE_SCALARS)?;
    if validate_agent_title(&cleaned).is_ok() {
        Some(cleaned)
    } else {
        None
    }
}
