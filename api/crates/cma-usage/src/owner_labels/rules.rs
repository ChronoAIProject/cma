#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use super::literal::has_substring;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures label_hex_rule(byte, result)))]
pub fn ascii_hex(byte: u8) -> bool {
    matches!(byte, b'0'..=b'9' | b'a'..=b'f' | b'A'..=b'F')
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures label_uuid_delimiter_rule(at, result)
))]
pub fn uuid_delimiter(at: usize) -> bool {
    matches!(at, 8 | 13 | 18 | 23)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires start <= text.len(), 36 <= text.len() - start,
    ensures label_uuid_window_rule(text@, start, result)
))]
pub fn uuid_in_window(text: &[u8], start: usize) -> bool {
    let mut pos = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            start <= text.len(), 36 <= text.len() - start, pos <= 36,
            forall |i: int| 0 <= i < pos ==> uuid_byte(#[trigger] text@[start as int + i], i),
        decreases 36 - pos
    ))]
    while pos < 36 {
        let byte = text[start + pos];
        let expected = if uuid_delimiter(pos) {
            byte == b'-'
        } else {
            ascii_hex(byte)
        };
        if !expected {
            return false;
        }
        pos += 1;
    }
    true
}

/// Find the historical canonical UUID pattern even when it is embedded in a longer token.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures label_uuid_scan_rule(text@, result)
))]
pub fn has_canonical_uuid(text: &[u8]) -> bool {
    if text.len() < 36 {
        return false;
    }
    let last = text.len() - 36;
    let mut start = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            text.len() >= 36, last == text.len() - 36, start <= last,
            forall |i: int| 0 <= i < start ==> !#[trigger] uuid_window(text@, i),
        decreases last - start
    ))]
    loop {
        if uuid_in_window(text, start) {
            return true;
        }
        if start == last {
            return false;
        }
        start += 1;
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires start <= text.len(),
        start == 0 || !label_token_byte(text@[start as int - 1]),
    ensures token_end_rule(text@, start, result)
))]
pub fn token_end(text: &[u8], start: usize) -> (usize, usize) {
    let mut end = start;
    let mut hyphens = 0usize;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            start <= end <= text.len(), hyphens <= end - start,
            forall |i: int| start <= i < end ==> label_token_byte(#[trigger] text@[i]),
            hyphens as int == text@.subrange(start as int, end as int).filter(|byte: u8| byte == b'-').len(),
        decreases text.len() - end
    ))]
    while end < text.len() {
        let byte = text[end];
        if byte == b'-' {
            hyphens += 1;
        } else if !ascii_hex(byte) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(token_end_rule(text@, start, (end, hyphens))); }
            return (end, hyphens);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let previous = text@.subrange(start as int, end as int);
            assert(text@.subrange(start as int, end as int + 1) =~= previous.push(byte));
            previous.lemma_filter_push(byte, |part: u8| part == b'-');
        }
        end += 1;
    }
    (end, hyphens)
}

/// Match an entire maximal hex/hyphen token of the historical redacted shapes.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures label_token_scan_rule(text@, result)
))]
pub fn has_identifier_run(text: &[u8]) -> bool {
    let mut start = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            start <= text.len(), start == 0 || !label_token_byte(text@[start as int - 1]),
            forall |left: int, right: int| 0 <= left < start && left <= right <= text.len()
                ==> !#[trigger] identifier_token(text@, left, right),
        decreases text.len() - start
    ))]
    while start < text.len() {
        let (end, hyphens) = token_end(text, start);
        let length = end - start;
        if (length == 36 && hyphens == 4) || (length >= 32 && hyphens == 0) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(identifier_token(text@, start as int, end as int)); }
            return true;
        }
        if end == text.len() {
            return false;
        }
        start = end + 1;
    }
    false
}

/// Recognize the identifier shapes excluded from public labels.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures identifier_result_rule(text@, result)
))]
pub fn contains_identifier(text: &[u8]) -> bool {
    let sandbox = [b's', b'b', b'x', b'_'];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(sandbox@[0] == 115 && sandbox@[1] == 98 && sandbox@[2] == 120 && sandbox@[3] == 95);
        assert(sandbox@ =~= seq![115u8, 98u8, 120u8, 95u8]);
    }
    has_substring(text, &sandbox) || has_canonical_uuid(text) || has_identifier_run(text)
}

/// Apply the public label policy to the actual trimmed text and original subject.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures public_label_result(text@, subject@, result)
))]
pub fn public_label_bytes(text: &[u8], subject: &[u8]) -> bool {
    !text.is_empty()
        && !has_substring(text, subject)
        && !contains_identifier(text)
        && crate::report_validation::no_control(text)
}
