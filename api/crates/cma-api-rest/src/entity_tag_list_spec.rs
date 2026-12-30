verus! {

pub open spec fn first_non_ows(bytes: Seq<u8>, index: int) -> bool {
    0 <= index <= bytes.len()
        && all_ows(bytes.subrange(0, index))
        && (index < bytes.len() ==> !ows(bytes[index]))
}

pub open spec fn list_match_or(matched: bool, rest: Option<bool>) -> Option<bool> {
    match rest {
        None => None,
        Some(rest_matched) => Some(matched || rest_matched),
    }
}

// The list grammar permits empty comma-separated members and optional whitespace.
// A nonempty member must be exactly one entity tag. A list with any malformed
// member has no match result, even if a valid member equals the expected tag.
/// The internal scan relation. Its equivalence to the member grammar is proved below.
pub open spec fn list_match(input: Seq<u8>, expected: Seq<u8>) -> Option<bool>
    decreases input.len()
{
    if input.len() == 0 {
        Some(false)
    } else if ows(input[0]) || input[0] == 44 {
        list_match(input.subrange(1, input.len() as int), expected)
    } else {
        let start = entity_tag_start(input);
        if exists|finish: int| #[trigger] input[finish] == 34 && entity_tag_closes(input, start, finish) {
            let finish = choose|finish: int| #[trigger] input[finish] == 34 && entity_tag_closes(input, start, finish);
            let tail = input.subrange(finish + 1, input.len() as int);
            let cut = choose|cut: int| first_non_ows(tail, cut);
            let matched = input.subrange(start, finish + 1) == expected;
            if cut == tail.len() {
                Some(matched)
            } else if 0 <= cut < tail.len() && tail[cut] == 44 {
                list_match_or(matched, list_match(tail.subrange(cut + 1, tail.len() as int), expected))
            } else {
                None
            }
        } else {
            None
        }
    }
}

pub open spec fn list_match_rule(input: Seq<u8>, expected: Seq<u8>, result: Option<bool>) -> bool {
    &&& (result.is_some() <==> exists|members: Seq<ValidatorMember>|
        #[trigger] valid_validator_members(input, members))
    &&& forall|members: Seq<ValidatorMember>| #[trigger] valid_validator_members(input, members)
        ==> result == Some(members_contain(members, expected))
}

pub open spec fn tag_equality_rule(a: Seq<u8>, b: Seq<u8>, result: bool) -> bool {
    (result <==> a == b)
}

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

}

verus! {

/// A member of the HTTP list grammar. Empty members have only optional whitespace.
pub enum ValidatorMember {
    Empty(Seq<u8>),
    Tag { before: Seq<u8>, wire: Seq<u8>, after: Seq<u8> },
}

pub open spec fn member_bytes(member: ValidatorMember) -> Seq<u8> {
    match member {
        ValidatorMember::Empty(ows) => ows,
        ValidatorMember::Tag { before, wire, after } => before + wire + after,
    }
}

pub open spec fn member_valid(member: ValidatorMember) -> bool {
    match member {
        ValidatorMember::Empty(ows) => all_ows(ows),
        ValidatorMember::Tag { before, wire, after } => {
            all_ows(before) && all_ows(after)
                && entity_tag_closes(wire, entity_tag_start(wire), wire.len() as int - 1)
        }
    }
}

pub open spec fn member_matches(member: ValidatorMember, expected: Seq<u8>) -> bool {
    match member {
        ValidatorMember::Empty(_) => false,
        ValidatorMember::Tag { wire, .. } => {
            wire.subrange(entity_tag_start(wire), wire.len() as int) == expected
        }
    }
}

/// Join complete grammar members with the list separator, irrespective of tag contents.
pub open spec fn join_members(members: Seq<ValidatorMember>) -> Seq<u8>
    decreases members.len()
{
    if members.len() == 0 {
        Seq::empty()
    } else if members.len() == 1 {
        member_bytes(members[0])
    } else {
        member_bytes(members[0]) + seq![44u8]
            + join_members(members.subrange(1, members.len() as int))
    }
}

pub open spec fn valid_validator_members(field: Seq<u8>, members: Seq<ValidatorMember>) -> bool {
    &&& members.len() > 0
    &&& field == join_members(members)
    &&& forall|i: int| 0 <= i < members.len() ==> member_valid(#[trigger] members[i])
}

pub open spec fn members_contain(members: Seq<ValidatorMember>, expected: Seq<u8>) -> bool {
    exists|i: int| 0 <= i < members.len() && member_matches(#[trigger] members[i], expected)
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

}

verus! {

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

}

verus! {

pub open spec fn single_wildcard(fields: Seq<&[u8]>) -> bool {
    fields.len() == 1 && wildcard_rule(fields[0]@, true, true)
}

pub open spec fn field_valid(field: Seq<u8>) -> bool {
    exists|members: Seq<ValidatorMember>| #[trigger] valid_validator_members(field, members)
}

pub open spec fn field_matches(field: Seq<u8>, expected: Seq<u8>) -> bool {
    exists|members: Seq<ValidatorMember>| #[trigger] valid_validator_members(field, members)
        && members_contain(members, expected)
}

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

pub open spec fn validator_fields_rule(fields: Seq<&[u8]>, etag: Seq<u8>, result: bool) -> bool {
    let expected = etag.subrange(entity_tag_start(etag), etag.len() as int);
    let valid = forall|i: int| 0 <= i < fields.len() ==> field_valid(#[trigger] fields[i]@);
    let hit = exists|i: int| 0 <= i < fields.len() && field_matches(#[trigger] fields[i]@, expected);
    (result <==> single_wildcard(fields) || (valid && hit))
}

pub open spec fn cache_response_rule(
    matched: bool, bytes: Seq<u8>, etag: Seq<u8>, response: CacheResponse,
) -> bool {
    &&& response.etag@ == etag
    &&& response.cache_control == "no-cache"
    &&& (matched ==> response.status == 304 && response.body.is_none() && response.content_type.is_none())
    &&& (!matched ==> response.status == 200 && response.body.is_some()
        && response.body.unwrap()@ == bytes && response.content_type == Some("application/json"))
}

}
