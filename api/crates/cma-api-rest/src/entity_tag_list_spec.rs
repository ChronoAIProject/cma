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
            let matched = input.subrange(start, finish + 1) =~= expected;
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
    result == list_match(input, expected)
}

pub open spec fn tag_equality_rule(a: Seq<u8>, b: Seq<u8>, result: bool) -> bool {
    (result <==> a =~= b)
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
        tag =~= input.subrange(entity_tag_start(input), entity_tag_start(input) + tag.len()),
        residual =~= input.subrange(entity_tag_start(input) + tag.len(), input.len() as int),
        leading_ows_rule(residual, remainder),
    ensures
        remainder.len() < input.len(),
        list_match(input, expected) == if remainder.len() == 0 {
            Some(tag =~= expected)
        } else if remainder[0] == 44 {
            list_match_or(tag =~= expected,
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
            =~= remainder.subrange(1, remainder.len() as int));
    }
}

}
