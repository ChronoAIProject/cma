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
    ::vstd::prelude::proof! {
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
    ::vstd::prelude::proof! {
        vstd::assert_seqs_equal!(a@ == b@);
    }
    true
}

/// Parse the complete validator field, including empty comma-separated members.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures list_match_rule(field@, expected@, result)))]
pub fn parse_entity_tag_list(field: &[u8], expected: &[u8]) -> Option<bool> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn unique_finish(bytes: Seq<u8>, start: int, left: int, right: int)
            requires entity_tag_closes(bytes, start, left), entity_tag_closes(bytes, start, right)
            ensures left == right
        {
            if left < right {
                assert(bytes[left] == 34);
                assert(entity_tag_payload(bytes, start, right));
                assert(false);
            }
            if right < left {
                assert(bytes[right] == 34);
                assert(entity_tag_payload(bytes, start, left));
                assert(false);
            }
        }

        proof fn unique_ows_cut(bytes: Seq<u8>, a: int, b: int)
            requires first_non_ows(bytes, a), first_non_ows(bytes, b)
            ensures a == b
        {
            if a < b {
                assert(bytes.subrange(0, b)[a] == bytes[a]);
                assert(ows(bytes.subrange(0, b)[a]));
                assert(false);
            }
            if b < a {
                assert(bytes.subrange(0, a)[b] == bytes[b]);
                assert(ows(bytes.subrange(0, a)[b]));
                assert(false);
            }
        }

        proof fn parsed_member(
            input: Seq<u8>,
            tag: Seq<u8>,
            residual: Seq<u8>,
            remainder: Seq<u8>,
            expected: Seq<u8>,
        )
            requires
                input.len() > 0 && !ows(input[0]) && input[0] != 44,
                entity_tag_closes(input, entity_tag_start(input), entity_tag_start(input) + tag.len() - 1),
                tag == input.subrange(entity_tag_start(input), entity_tag_start(input) + tag.len()),
                residual == input.subrange(entity_tag_start(input) + tag.len(), input.len() as int),
                leading_ows_rule(residual, remainder),
            ensures
                remainder.len() < input.len(),
                list_match(input, expected) == if remainder.len() == 0 {
                    Some(tag == expected)
                } else if remainder[0] == 44 {
                    list_match_or(tag == expected,
                        list_match(remainder.subrange(1, remainder.len() as int), expected))
                } else {
                    None
                },
        {
            let start = entity_tag_start(input);
            let end = start + tag.len() - 1;
            assert(input[end] == 34);
            let chosen_end = choose|finish: int| #[trigger] input[finish] == 34 && entity_tag_closes(input, start, finish);
            unique_finish(input, start, end, chosen_end);

            let cut = residual.len() - remainder.len();
            assert(first_non_ows(residual, cut));
            let chosen_cut = choose|offset: int| first_non_ows(residual, offset);
            unique_ows_cut(residual, cut, chosen_cut);
            reveal_with_fuel(list_match, 1);
            if remainder.len() > 0 && remainder[0] == 44 {
                assert(residual.subrange(cut + 1, residual.len() as int)
                    == remainder.subrange(1, remainder.len() as int));
            }
        }

        proof fn list_ignores_leading_ows(
            prefix: Seq<u8>,
            field: Seq<u8>,
            expected: Seq<u8>,
        )
            requires all_ows(prefix)
            ensures list_match(prefix + field, expected) == list_match(field, expected)
            decreases prefix.len()
        {
            reveal_with_fuel(list_match, 1);
            if prefix.len() == 0 {
                vstd::assert_seqs_equal!(prefix + field == field);
            } else {
                let rest = prefix.subrange(1, prefix.len() as int);
                assert forall|i: int| 0 <= i < rest.len() implies ows(#[trigger] rest[i]) by {
                    assert(rest[i] == prefix[i + 1]);
                };
                assert(ows(prefix[0]));
                let joined = prefix + field;
                vstd::assert_seqs_equal!(joined.subrange(1, joined.len() as int) == rest + field);
                list_ignores_leading_ows(rest, field, expected);
            }
        }

        proof fn find_ows_cut(bytes: Seq<u8>) -> (cut: int)
            ensures first_non_ows(bytes, cut)
            decreases bytes.len()
        {
            if bytes.len() == 0 || !ows(bytes[0]) {
                0
            } else {
                let rest = bytes.subrange(1, bytes.len() as int);
                let rest_cut = find_ows_cut(rest);
                let cut = rest_cut + 1;
                assert forall|i: int| 0 <= i < cut
                    implies ows(#[trigger] bytes.subrange(0, cut)[i]) by {
                    if i > 0 {
                        assert(rest.subrange(0, rest_cut)[i - 1] == bytes.subrange(0, cut)[i]);
                    }
                };
                cut
            }
        }

        proof fn contains_head_and_tail(members: Seq<ValidatorMember>, expected: Seq<u8>)
            requires members.len() > 0
            ensures members_contain(members, expected) ==
                (member_matches(members[0], expected)
                    || members_contain(members.subrange(1, members.len() as int), expected))
        {
            let tail = members.subrange(1, members.len() as int);
            if members_contain(tail, expected) {
                let i = choose|i: int| 0 <= i < tail.len() && member_matches(#[trigger] tail[i], expected);
                assert(members[i + 1] == tail[i]);
            }
            if members_contain(members, expected) {
                let i = choose|i: int| 0 <= i < members.len() && member_matches(#[trigger] members[i], expected);
                if i > 0 {
                    assert(tail[i - 1] == members[i]);
                }
            }
        }

        proof fn member_then_tail(
            member: ValidatorMember,
            other: Seq<u8>,
            expected: Seq<u8>,
            separator: bool,
        )
            requires member_valid(member), !separator ==> other.len() == 0
            ensures list_match(
                member_bytes(member) + (if separator { seq![44u8] + other } else { Seq::empty() }),
                expected,
            ) == (if separator {
                list_match_or(member_matches(member, expected), list_match(other, expected))
            } else {
                Some(member_matches(member, expected))
            })
        {
            let after_sep = if separator { seq![44u8] + other } else { Seq::empty() };
            if separator {
                vstd::assert_seqs_equal!(after_sep.subrange(1, after_sep.len() as int) == other);
            }
            match member {
                ValidatorMember::Empty(ws) => {
                    list_ignores_leading_ows(ws, after_sep, expected);
                    reveal_with_fuel(list_match, 1);
                }
                ValidatorMember::Tag { before, wire, after } => {
                    let raw = wire + (after + after_sep);
                    let start = entity_tag_start(wire);
                    let end = wire.len() as int - 1;
                    assert(wire.len() >= 2);
                    assert(raw[0] == wire[0] && raw[1] == wire[1]);
                    assert(entity_tag_start(raw) == start);
                    assert(raw[end] == 34 && raw[start] == 34);
                    assert forall|i: int| start < i < end implies
                        #[trigger] raw[i] == 33 || 35 <= raw[i] <= 126 || 128 <= raw[i] by {
                        assert(raw[i] == wire[i]);
                    };
                    assert(entity_tag_closes(raw, start, end));
                    assert(!ows(raw[0]) && raw[0] != 44);
                    let residual = after + after_sep;
                    assert forall|i: int| 0 <= i < after.len() implies
                        ows(#[trigger] residual.subrange(0, after.len() as int)[i]) by {
                        assert(residual.subrange(0, after.len() as int)[i] == after[i]);
                    };
                    vstd::assert_seqs_equal!(raw.subrange(start, end + 1) == wire.subrange(start, wire.len() as int));
                    vstd::assert_seqs_equal!(raw.subrange(end + 1, raw.len() as int) == residual);
                    vstd::assert_seqs_equal!(residual.subrange(after.len() as int, residual.len() as int) == after_sep);
                    assert(leading_ows_rule(residual, after_sep));
                    parsed_member(raw, wire.subrange(start, wire.len() as int), residual, after_sep, expected);
                    let full = member_bytes(member) + after_sep;
                    vstd::assert_seqs_equal!(full == before + raw);
                    list_ignores_leading_ows(before, raw, expected);
                }
            }
        }

        proof fn valid_members_imply_model(
            field: Seq<u8>,
            members: Seq<ValidatorMember>,
            expected: Seq<u8>,
        )
            requires valid_validator_members(field, members)
            ensures list_match(field, expected) == Some(members_contain(members, expected))
            decreases members.len()
        {
            reveal_with_fuel(join_members, 1);
            let tail = members.subrange(1, members.len() as int);
            assert(member_valid(members[0]));
            contains_head_and_tail(members, expected);
            if members.len() == 1 {
                vstd::assert_seqs_equal!(member_bytes(members[0]) + Seq::<u8>::empty() == field);
                member_then_tail(members[0], Seq::empty(), expected, false);
            } else {
                assert forall|i: int| 0 <= i < tail.len() implies
                    member_valid(#[trigger] tail[i]) by {
                    assert(tail[i] == members[i + 1]);
                };
                let tail_bytes = join_members(tail);
                valid_members_imply_model(tail_bytes, tail, expected);
                vstd::assert_seqs_equal!(member_bytes(members[0]) + (seq![44u8] + tail_bytes) == field);
                member_then_tail(members[0], tail_bytes, expected, true);
            }
        }

        proof fn singleton_member(member: ValidatorMember) -> (members: Seq<ValidatorMember>)
            requires member_valid(member)
            ensures valid_validator_members(member_bytes(member), members)
        {
            reveal_with_fuel(join_members, 1);
            seq![member]
        }

        proof fn insert_member(
            member: ValidatorMember,
            field: Seq<u8>,
            tail: Seq<ValidatorMember>,
        ) -> (members: Seq<ValidatorMember>)
            requires member_valid(member), valid_validator_members(field, tail)
            ensures valid_validator_members(member_bytes(member) + seq![44u8] + field, members)
        {
            reveal_with_fuel(join_members, 1);
            let members = seq![member] + tail;
            assert(members[0] == member);
            vstd::assert_seqs_equal!(members.subrange(1, members.len() as int) == tail);
            assert forall|i: int| 0 <= i < members.len()
                implies member_valid(#[trigger] members[i]) by {
                if i > 0 {
                    assert(members[i] == tail[i - 1]);
                }
            };
            members
        }

        proof fn prefix_ows_to_member(value: u8, member: ValidatorMember) -> (first: ValidatorMember)
            requires ows(value), member_valid(member)
            ensures member_valid(first), member_bytes(first) == seq![value] + member_bytes(member)
        {
            match member {
                ValidatorMember::Empty(bytes) => {
                    let combined = seq![value] + bytes;
                    assert forall|j: int| 0 <= j < combined.len() implies ows(#[trigger] combined[j]) by {
                        if j > 0 {
                            assert(combined[j] == bytes[j - 1]);
                        }
                    };
                    ValidatorMember::Empty(combined)
                },
                ValidatorMember::Tag { before, wire, after } => {
                    let combined = seq![value] + before;
                    assert forall|j: int| 0 <= j < combined.len() implies ows(#[trigger] combined[j]) by {
                        if j > 0 {
                            assert(combined[j] == before[j - 1]);
                        }
                    };
                    vstd::assert_seqs_equal!(combined + wire + after == seq![value] + (before + wire + after));
                    ValidatorMember::Tag { before: combined, wire, after }
                }
            }
        }

        proof fn prepend_list_whitespace(
            value: u8,
            field: Seq<u8>,
            members: Seq<ValidatorMember>,
        ) -> (updated: Seq<ValidatorMember>)
            requires ows(value), valid_validator_members(field, members)
            ensures valid_validator_members(seq![value] + field, updated)
        {
            reveal_with_fuel(join_members, 1);
            let first = prefix_ows_to_member(value, members[0]);
            let updated = members.update(0, first);
            assert forall|i: int| 0 <= i < updated.len() implies member_valid(#[trigger] updated[i]) by {
                if i > 0 {
                    assert(updated[i] == members[i]);
                }
            };
            if members.len() == 1 {
                assert(join_members(updated) == member_bytes(first));
                assert(field == member_bytes(members[0]));
            } else {
                let tail = members.subrange(1, members.len() as int);
                vstd::assert_seqs_equal!(updated.subrange(1, updated.len() as int) == tail);
                let tail_bytes = seq![44u8] + join_members(tail);
                vstd::assert_seqs_equal!(member_bytes(first) + tail_bytes == seq![value] + field);
                vstd::assert_seqs_equal!(member_bytes(first) + tail_bytes == join_members(updated));
            }
            assert(valid_validator_members(seq![value] + field, updated));
            updated
        }

        proof fn model_has_member_partition(
            field: Seq<u8>,
            expected: Seq<u8>,
        ) -> (members: Seq<ValidatorMember>)
            requires list_match(field, expected).is_some()
            ensures valid_validator_members(field, members)
            decreases field.len()
        {
            reveal_with_fuel(list_match, 1);
            if field.len() == 0 {
                singleton_member(ValidatorMember::Empty(field))
            } else if ows(field[0]) {
                let tail = field.subrange(1, field.len() as int);
                let remaining = model_has_member_partition(tail, expected);
                vstd::assert_seqs_equal!(seq![field[0]] + tail == field);
                prepend_list_whitespace(field[0], tail, remaining)
            } else if field[0] == 44 {
                let tail = field.subrange(1, field.len() as int);
                let remaining = model_has_member_partition(tail, expected);
                vstd::assert_seqs_equal!(Seq::<u8>::empty() + seq![44u8] + tail == field);
                insert_member(ValidatorMember::Empty(Seq::empty()), tail, remaining)
            } else {
                let start = entity_tag_start(field);
                let end = choose|i: int| #[trigger] field[i] == 34 && entity_tag_closes(field, start, i);
                let raw = field.subrange(0, end + 1);
                let residual = field.subrange(end + 1, field.len() as int);
                let cut = find_ows_cut(residual);
                let chosen_cut = choose|i: int| first_non_ows(residual, i);
                unique_ows_cut(residual, cut, chosen_cut);
                let space = residual.subrange(0, cut);
                assert(raw.len() >= 2);
                assert(raw[0] == field[0] && raw[1] == field[1]);
                assert(entity_tag_start(raw) == start);
                assert(raw[start] == 34 && raw[end] == 34);
                assert forall|i: int| start < i < end implies
                    #[trigger] raw[i] == 33 || 35 <= raw[i] <= 126 || 128 <= raw[i] by {
                    assert(raw[i] == field[i]);
                };
                let tag = ValidatorMember::Tag { before: Seq::empty(), wire: raw, after: space };
                assert(member_valid(tag));
                if cut == residual.len() {
                    vstd::assert_seqs_equal!(member_bytes(tag) == field);
                    singleton_member(tag)
                } else {
                    assert(0 <= cut < residual.len() && residual[cut] == 44);
                    let tail = residual.subrange(cut + 1, residual.len() as int);
                    assert(tail.len() < field.len());
                    let remaining = model_has_member_partition(tail, expected);
                    vstd::assert_seqs_equal!(member_bytes(tag) + seq![44u8] + tail == field);
                    insert_member(tag, tail, remaining)
                }
            }
        }

        proof fn model_agrees_with_member_grammar(field: Seq<u8>, expected: Seq<u8>)
            ensures list_match_rule(field, expected, list_match(field, expected))
        {
            if list_match(field, expected).is_some() {
                let members = model_has_member_partition(field, expected);
                assert(valid_validator_members(field, members));
            }
            assert forall|members: Seq<ValidatorMember>| #[trigger] valid_validator_members(field, members)
                implies list_match(field, expected) == Some(members_contain(members, expected)) by {
                valid_members_imply_model(field, members, expected);
            };
        }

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
            ::vstd::prelude::proof! { reveal_with_fuel(list_match, 1); }
            return Some(matched);
        }
        if matches!(input[0], b' ' | b'\t' | b',') {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { reveal_with_fuel(list_match, 1); }
            input = &input[1..input.len()];
            continue;
        }
        let Some((tag, residual)) = parse_entity_tag(input) else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { reveal_with_fuel(list_match, 1); }
            return None;
        };
        let remainder = trim_ows_start(residual);
        let member_matches = entity_tag_equal(tag, expected);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            proof fn unique_finish(bytes: Seq<u8>, start: int, left: int, right: int)
                requires entity_tag_closes(bytes, start, left), entity_tag_closes(bytes, start, right)
                ensures left == right
            {
                if left < right {
                    assert(bytes[left] == 34);
                    assert(entity_tag_payload(bytes, start, right));
                    assert(false);
                }
                if right < left {
                    assert(bytes[right] == 34);
                    assert(entity_tag_payload(bytes, start, left));
                    assert(false);
                }
            }

            proof fn unique_ows_cut(bytes: Seq<u8>, a: int, b: int)
                requires first_non_ows(bytes, a), first_non_ows(bytes, b)
                ensures a == b
            {
                if a < b {
                    assert(bytes.subrange(0, b)[a] == bytes[a]);
                    assert(ows(bytes.subrange(0, b)[a]));
                    assert(false);
                }
                if b < a {
                    assert(bytes.subrange(0, a)[b] == bytes[b]);
                    assert(ows(bytes.subrange(0, a)[b]));
                    assert(false);
                }
            }

            proof fn parsed_member(
                input: Seq<u8>,
                tag: Seq<u8>,
                residual: Seq<u8>,
                remainder: Seq<u8>,
                expected: Seq<u8>,
            )
                requires
                    input.len() > 0 && !ows(input[0]) && input[0] != 44,
                    entity_tag_closes(input, entity_tag_start(input), entity_tag_start(input) + tag.len() - 1),
                    tag == input.subrange(entity_tag_start(input), entity_tag_start(input) + tag.len()),
                    residual == input.subrange(entity_tag_start(input) + tag.len(), input.len() as int),
                    leading_ows_rule(residual, remainder),
                ensures
                    remainder.len() < input.len(),
                    list_match(input, expected) == if remainder.len() == 0 {
                        Some(tag == expected)
                    } else if remainder[0] == 44 {
                        list_match_or(tag == expected,
                            list_match(remainder.subrange(1, remainder.len() as int), expected))
                    } else {
                        None
                    },
            {
                let start = entity_tag_start(input);
                let end = start + tag.len() - 1;
                assert(input[end] == 34);
                let chosen_end = choose|finish: int| #[trigger] input[finish] == 34 && entity_tag_closes(input, start, finish);
                unique_finish(input, start, end, chosen_end);

                let cut = residual.len() - remainder.len();
                assert(first_non_ows(residual, cut));
                let chosen_cut = choose|offset: int| first_non_ows(residual, offset);
                unique_ows_cut(residual, cut, chosen_cut);
                reveal_with_fuel(list_match, 1);
                if remainder.len() > 0 && remainder[0] == 44 {
                    assert(residual.subrange(cut + 1, residual.len() as int)
                        == remainder.subrange(1, remainder.len() as int));
                }
            }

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
        ::vstd::prelude::proof! {
            proof fn field_outcome(field: Seq<u8>, expected: Seq<u8>, parsed: Option<bool>)
                requires list_match_rule(field, expected, parsed)
                ensures
                    parsed.is_some() == field_valid(field),
                    (parsed == Some(true)) == field_matches(field, expected)
            {
                if parsed == Some(true) {
                    let members = choose|m: Seq<ValidatorMember>| #[trigger] valid_validator_members(field, m);
                    assert(members_contain(members, expected));
                }
                if field_matches(field, expected) {
                    let members = choose|m: Seq<ValidatorMember>| #[trigger] valid_validator_members(field, m)
                        && members_contain(m, expected);
                    assert(parsed == Some(members_contain(members, expected)));
                }
            }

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
