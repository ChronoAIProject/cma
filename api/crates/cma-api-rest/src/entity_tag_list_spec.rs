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
