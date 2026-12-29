verus! {

pub open spec fn entity_tag_start(input: Seq<u8>) -> int {
    if input.len() >= 2 && input[0] == 87 && input[1] == 47 {
        2
    } else {
        0
    }
}

pub open spec fn entity_tag_payload(input: Seq<u8>, start: int, end: int) -> bool {
    forall|i: int| start < i < end ==> {
        let byte = #[trigger] input[i];
        byte == 33 || 35 <= byte <= 126 || 128 <= byte
    }
}

pub open spec fn entity_tag_closes(input: Seq<u8>, start: int, end: int) -> bool {
    0 <= start < end < input.len()
        && input[start] == 34
        && input[end] == 34
        && entity_tag_payload(input, start, end)
}

pub open spec fn entity_tag_rule(input: Seq<u8>, result: Option<(&[u8], &[u8])>) -> bool {
    let start = entity_tag_start(input);
    match result {
        Some((tag, rest)) => {
            let end = start + tag@.len() - 1;
            entity_tag_closes(input, start, end)
                && tag@ =~= input.subrange(start, end + 1)
                && rest@ =~= input.subrange(end + 1, input.len() as int)
        },
        None => !(exists|end: int| #[trigger] input[end] == 34
            && entity_tag_closes(input, start, end)),
    }
}

}

verus! {

pub open spec fn ows(value: u8) -> bool {
    value == 32 || value == 9
}

pub open spec fn all_ows(bytes: Seq<u8>) -> bool {
    forall|index: int| 0 <= index < bytes.len() ==> ows(#[trigger] bytes[index])
}

pub open spec fn leading_ows_rule(bytes: Seq<u8>, result: Seq<u8>) -> bool {
    let length = bytes.len() - result.len();
    &&& 0 <= length <= bytes.len()
    &&& all_ows(bytes.subrange(0, length))
    &&& result =~= bytes.subrange(length, bytes.len() as int)
    &&& (result.len() > 0 ==> !ows(result[0]))
}

pub open spec fn trailing_ows_rule(bytes: Seq<u8>, result: Seq<u8>) -> bool {
    &&& result.len() <= bytes.len()
    &&& all_ows(bytes.subrange(result.len() as int, bytes.len() as int))
    &&& result =~= bytes.subrange(0, result.len() as int)
    &&& (result.len() > 0 ==> !ows(result[result.len() as int - 1]))
}

pub open spec fn wildcard_rule(bytes: Seq<u8>, single: bool, result: bool) -> bool {
    (result <==> single && exists|index: int| 0 <= index < bytes.len()
        && #[trigger] bytes[index] == 42
        && all_ows(bytes.subrange(0, index))
        && all_ows(bytes.subrange(index + 1, bytes.len() as int)))
}

}
