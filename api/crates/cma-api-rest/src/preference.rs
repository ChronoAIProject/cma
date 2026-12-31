//! Match a complete HTTP Prefer token after the header has been decoded as ASCII.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("preference_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prefer_rule(field@, requested@, result)))]
pub fn prefer_field_matches(field: &[u8], requested: &[u8]) -> bool {
    let mut start = 0;
    let mut end = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start <= end <= field.len(),
            start == 0 || field@[start as int - 1] == b',',
            forall|i: int| start <= i < end ==> #[trigger] field@[i] != b',',
            forall|a: int, b: int| 0 <= a <= b < start && #[trigger] member(field@, a, b)
                ==> !matches_token(field@.subrange(a, b), requested@),
        decreases field.len() - end
    ))]
    loop {
        if end == field.len() || field[end] == b',' {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn completed_member(field: Seq<u8>, start: int, end: int)
                    requires member(field, start, end)
                    ensures forall|a: int, b: int| #[trigger] member(field, a, b) && start <= b <= end
                        ==> a == start && b == end
                {
                    assert forall|a: int, b: int| #[trigger] member(field, a, b) && start <= b <= end
                        implies a == start && b == end by {
                        if b < end {
                            assert(field[b] != b',');
                        }
                        if a < start {
                            assert(field[start - 1] != b',');
                        }
                        if start < a {
                            assert(field[a - 1] != b',');
                        }
                    }
                }

                completed_member(field@, start as int, end as int);
            }
            if matches_preference(&field[start..end], requested) {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(member(field@, start as int, end as int));
                    assert(matches_token(field@.subrange(start as int, end as int), requested@));
                }
                return true;
            }
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert forall|a: int, b: int| 0 <= a <= b <= end && #[trigger] member(field@, a, b)
                    implies !matches_token(field@.subrange(a, b), requested@) by {
                    if b >= start {
                        assert(a == start && b == end);
                    }
                }
            }
            if end == field.len() {
                return false;
            }
            start = end + 1;
        }
        end += 1;
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prefer_member_rule(token@, requested@, result)))]
pub fn matches_preference(token: &[u8], requested: &[u8]) -> bool {
    let mut start = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start <= token.len(),
            forall|i: int| 0 <= i < start ==> whitespace(#[trigger] token@[i]),
        decreases token.len() - start
    ))]
    while start < token.len() && is_whitespace(token[start]) {
        start += 1;
    }
    let mut end = token.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start <= end <= token.len(),
            start == token.len() || !whitespace(token@[start as int]),
            forall|i: int| 0 <= i < start ==> whitespace(#[trigger] token@[i]),
            forall|i: int| end <= i < token.len() ==> whitespace(#[trigger] token@[i]),
        decreases end - start
    ))]
    while end > start && is_whitespace(token[end - 1]) {
        end -= 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn unique_trim(token: Seq<u8>, start: int, end: int)
            requires trimmed(token, start, end)
            ensures forall|a: int, b: int| #[trigger] trimmed(token, a, b) ==> a == start && b == end
        {
            assert forall|a: int, b: int| #[trigger] trimmed(token, a, b)
                implies a == start && b == end by {
                if a < start {
                    assert(whitespace(token[a]));
                }
                if start < a {
                    assert(whitespace(token[start]));
                }
                if b < end {
                    assert(whitespace(token[end - 1]));
                }
                if end < b {
                    assert(whitespace(token[b - 1]));
                }
            }
        }

        unique_trim(token@, start as int, end as int);
    }
    if end - start != requested.len() {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= requested.len(), end - start == requested.len(), start <= end <= token.len(),
            trimmed(token@, start as int, end as int),
            forall|a: int, b: int| #[trigger] trimmed(token@, a, b) ==> a == start && b == end,
            forall|j: int| 0 <= j < start ==> whitespace(#[trigger] token@[j]),
            forall|j: int| end <= j < token.len() ==> whitespace(#[trigger] token@[j]),
            forall|j: int| 0 <= j < i ==> fold(#[trigger] token@[start as int + j]) == fold(requested@[j]),
        decreases requested.len() - i
    ))]
    while i < requested.len() {
        if lower(token[start + i]) != lower(requested[i]) {
            return false;
        }
        i += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(trimmed(token@, start as int, end as int));
        assert(matches_token(token@, requested@));
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures prefer_whitespace_rule(byte, r)))]
pub fn is_whitespace(byte: u8) -> bool {
    matches!(byte, b' ' | 9..=13)
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures prefer_case_rule(byte, r)))]
pub fn lower(byte: u8) -> u8 {
    if byte.is_ascii_uppercase() {
        byte + 32
    } else {
        byte
    }
}

/// Match a whole decoded Prefer member without folding case.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_prefer_field_rule(field@, requested@, result)))]
pub fn exact_prefer_field_matches(field: &[u8], requested: &[u8]) -> bool {
    let mut start = 0;
    let mut end = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start <= end <= field.len(),
            start == 0 || field@[start as int - 1] == b',',
            forall|i: int| start <= i < end ==> #[trigger] field@[i] != b',',
            forall|a: int, b: int| 0 <= a <= b < start && #[trigger] member(field@, a, b)
                ==> !exact_prefer_token(field@.subrange(a, b), requested@),
        decreases field.len() - end
    ))]
    loop {
        if end == field.len() || field[end] == b',' {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn completed_member(field: Seq<u8>, start: int, end: int)
                    requires member(field, start, end)
                    ensures forall|a: int, b: int| #[trigger] member(field, a, b) && start <= b <= end
                        ==> a == start && b == end
                {
                    assert forall|a: int, b: int| #[trigger] member(field, a, b) && start <= b <= end
                        implies a == start && b == end by {
                        if b < end {
                            assert(field[b] != b',');
                        }
                        if a < start {
                            assert(field[start - 1] != b',');
                        }
                        if start < a {
                            assert(field[a - 1] != b',');
                        }
                    }
                }

                completed_member(field@, start as int, end as int);
            }
            if exact_prefer_member_matches(&field[start..end], requested) {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(member(field@, start as int, end as int));
                    assert(exact_prefer_token(field@.subrange(start as int, end as int), requested@));
                }
                return true;
            }
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert forall|a: int, b: int| 0 <= a <= b <= end && #[trigger] member(field@, a, b)
                    implies !exact_prefer_token(field@.subrange(a, b), requested@) by {
                        if b >= start {
                            assert(a == start && b == end);
                        }
                }
            }
            if end == field.len() {
                return false;
            }
            start = end + 1;
        }
        end += 1;
    }
}

/// Trim a decoded header member and compare the remaining bytes exactly.
/// HTTP HeaderValue::to_str admits visible ASCII and HTAB before this call.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_prefer_member_rule(token@, requested@, result)))]
pub fn exact_prefer_member_matches(token: &[u8], requested: &[u8]) -> bool {
    let mut start = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start <= token.len(),
            forall|i: int| 0 <= i < start ==> whitespace(#[trigger] token@[i]),
        decreases token.len() - start
    ))]
    while start < token.len() && is_whitespace(token[start]) {
        start += 1;
    }
    let mut end = token.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start <= end <= token.len(),
            start == token.len() || !whitespace(token@[start as int]),
            forall|i: int| 0 <= i < start ==> whitespace(#[trigger] token@[i]),
            forall|i: int| end <= i < token.len() ==> whitespace(#[trigger] token@[i]),
        decreases end - start
    ))]
    while end > start && is_whitespace(token[end - 1]) {
        end -= 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(trimmed(token@, start as int, end as int));
        proof fn unique_trim(token: Seq<u8>, start: int, end: int)
            requires trimmed(token, start, end)
            ensures forall|a: int, b: int| #[trigger] trimmed(token, a, b) ==> a == start && b == end
        {
            assert forall|a: int, b: int| #[trigger] trimmed(token, a, b)
                implies a == start && b == end by {
                if a < start {
                    assert(whitespace(token[a]));
                }
                if start < a {
                    assert(whitespace(token[start]));
                }
                if b < end {
                    assert(whitespace(token[end - 1]));
                }
                if end < b {
                    assert(whitespace(token[b - 1]));
                }
            }
        }

        unique_trim(token@, start as int, end as int);
    }
    crate::entity_tag_equal(&token[start..end], requested)
}
