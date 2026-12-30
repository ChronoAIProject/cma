#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("entity_tag_spec.rs");

/// Parses one RFC 9110 entity tag. Returns the quoted opaque tag, with any
/// leading `W/` removed, and all bytes following the closing quote.
// Rule — Decode one quoted entity tag and its remainder, accepting only the exact weak prefix and allowed opaque bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures entity_tag_rule(input@, result)))]
pub fn parse_entity_tag(input: &[u8]) -> Option<(&[u8], &[u8])> {
    let start = if input.len() >= 2 && input[0] == b'W' && input[1] == b'/' {
        2
    } else {
        0
    };
    if start == input.len() || input[start] != b'"' {
        return None;
    }

    let mut end = start + 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            start as int == entity_tag_start(input@),
            input@[start as int] == 34,
            start < end <= input.len(),
            entity_tag_payload(input@, start as int, end as int),
        decreases input.len() - end
    ))]
    while end < input.len() {
        let byte = input[end];
        if byte == b'"' {
            let after = end + 1;
            return Some((&input[start..after], &input[after..input.len()]));
        }
        if !(byte == b'!' || (b'#'..=b'~').contains(&byte) || byte >= 0x80) {
            return None;
        }
        end += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures leading_ows_rule(bytes@, result@)))]
pub fn trim_ows_start(bytes: &[u8]) -> &[u8] {
    let mut start = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start <= bytes.len(),
            all_ows(bytes@.subrange(0, start as int)),
        decreases bytes.len() - start
    ))]
    while start < bytes.len() && matches!(bytes[start], b' ' | b'\t') {
        start += 1;
    }
    &bytes[start..bytes.len()]
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trailing_ows_rule(bytes@, result@)))]
pub fn trim_ows_end(bytes: &[u8]) -> &[u8] {
    let mut end = bytes.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant end <= bytes.len(),
            forall|i: int| end <= i < bytes.len() ==> ows(#[trigger] bytes@[i]),
        decreases end
    ))]
    while end > 0 && matches!(bytes[end - 1], b' ' | b'\t') {
        end -= 1;
    }
    &bytes[0..end]
}

/// A single field of optional whitespace, one star, and optional whitespace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures wildcard_rule(bytes@, single, result)))]
pub fn entity_tag_wildcard(bytes: &[u8], single: bool) -> bool {
    if !single {
        return false;
    }
    let suffix = trim_ows_start(bytes);
    let trimmed = trim_ows_end(suffix);
    let match_star = trimmed.len() == 1 && trimmed[0] == b'*';
    #[cfg(verus_keep_ghost)]
    proof! {
        let start = bytes.len() - suffix.len();
        assert forall|index: int| 0 <= index < bytes.len()
            && #[trigger] bytes@[index] == 42
            && all_ows(bytes@.subrange(0, index))
            && all_ows(bytes@.subrange(index + 1, bytes.len() as int))
            implies match_star by {
            if index < start {
                assert(bytes@.subrange(0, start)[index] == 42);
            }
            if start < index {
                assert(bytes@.subrange(0, index)[start] == suffix@[0]);
            }
            assert(index == start);
            assert(suffix@[0] == 42);
            if trimmed.len() == 0 {
                assert(suffix@.subrange(0, suffix.len() as int)[0] == 42);
                assert(ows(suffix@.subrange(0, suffix.len() as int)[0]));
                assert(false);
            }
            if trimmed.len() > 1 {
                let last = trimmed.len() as int - 1;
                let trailing = bytes@.subrange(index + 1, bytes.len() as int);
                assert(trailing[last - 1] == trimmed@[last]);
                assert(ows(trailing[last - 1]));
                assert(false);
            }
            assert(trimmed.len() == 1);
            assert(trimmed@[0] == 42);
        }
        if match_star {
            assert(bytes@[start] == 42);
            assert forall|k: int| 0 <= k < bytes.len() - start - 1
                implies ows(#[trigger] bytes@.subrange(start + 1, bytes.len() as int)[k]) by {
                assert(bytes@.subrange(start + 1, bytes.len() as int)[k]
                    == suffix@.subrange(1, suffix.len() as int)[k]);
            }
        }
    }
    match_star
}

#[cfg(verus_keep_ghost)]
include!("entity_tag_list_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures tag_equality_rule(a@, b@, result)))]
pub fn entity_tag_equal(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= a.len() == b.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] a@[i] == b@[i],
        decreases a.len() - index
    ))]
    while index < a.len() {
        if a[index] != b[index] {
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        vstd::assert_seqs_equal!(a@ == b@);
    }
    true
}

/// Parse the complete validator field, including empty comma-separated members.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures list_match_rule(field@, expected@, result)))]
pub fn parse_entity_tag_list(field: &[u8], expected: &[u8]) -> Option<bool> {
    #[cfg(verus_keep_ghost)]
    proof! {
        model_agrees_with_member_grammar(field@, expected@);
    }
    let mut matched = false;
    let mut input = field;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant list_match(field@, expected@) == list_match_or(matched, list_match(input@, expected@)),
            list_match_rule(field@, expected@, list_match(field@, expected@)),
        decreases input.len()
    ))]
    loop {
        if input.is_empty() {
            #[cfg(verus_keep_ghost)]
            proof! { reveal_with_fuel(list_match, 1); }
            return Some(matched);
        }
        if matches!(input[0], b' ' | b'\t' | b',') {
            #[cfg(verus_keep_ghost)]
            proof! { reveal_with_fuel(list_match, 1); }
            input = &input[1..input.len()];
            continue;
        }
        let Some((tag, residual)) = parse_entity_tag(input) else {
            #[cfg(verus_keep_ghost)]
            proof! { reveal_with_fuel(list_match, 1); }
            return None;
        };
        let remainder = trim_ows_start(residual);
        let member_matches = entity_tag_equal(tag, expected);
        #[cfg(verus_keep_ghost)]
        proof! {
            parsed_member(input@, tag@, residual@, remainder@, expected@);
        }
        matched |= member_matches;
        if remainder.is_empty() {
            return Some(matched);
        }
        if remainder[0] != b',' {
            return None;
        }
        input = &remainder[1..remainder.len()];
    }
}

/// One wildcard stands alone. Otherwise every field must parse and one must match.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures validator_fields_rule(fields@, etag@, result)))]
pub fn validator_fields(fields: &[&[u8]], etag: &[u8]) -> bool {
    if fields.len() == 1 && entity_tag_wildcard(fields[0], true) {
        return true;
    }
    let expected = if etag.len() >= 2 && etag[0] == b'W' && etag[1] == b'/' {
        &etag[2..etag.len()]
    } else {
        etag
    };
    let mut matched = false;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= fields.len(),
            expected@ == etag@.subrange(entity_tag_start(etag@), etag.len() as int),
            !single_wildcard(fields@),
            forall|i: int| 0 <= i < index ==> field_valid(#[trigger] fields@[i]@),
            matched <==> exists|i: int| 0 <= i < index && field_matches(#[trigger] fields@[i]@, expected@),
        decreases fields.len() - index
    ))]
    while index < fields.len() {
        let parsed = parse_entity_tag_list(fields[index], expected);
        #[cfg(verus_keep_ghost)]
        proof! {
            field_outcome(fields@[index as int]@, expected@, parsed);
        }
        let Some(hit) = parsed else {
            return crate::revalidate(true, matched);
        };
        matched |= hit;
        index += 1;
    }
    crate::revalidate(false, matched)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CacheResponse<'a> {
    pub status: u16,
    pub body: Option<&'a [u8]>,
    pub content_type: Option<&'static str>,
    pub etag: &'a [u8],
    pub cache_control: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cache_response_rule(matched, bytes@, etag@, result)))]
pub fn cache_response<'a>(matched: bool, bytes: &'a [u8], etag: &'a [u8]) -> CacheResponse<'a> {
    CacheResponse {
        status: if matched { 304 } else { 200 },
        body: if matched { None } else { Some(bytes) },
        content_type: if matched {
            None
        } else {
            Some("application/json")
        },
        etag,
        cache_control: "no-cache",
    }
}
