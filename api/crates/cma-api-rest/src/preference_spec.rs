verus! {

pub open spec fn fold(byte: u8) -> u8 {
    if 65 <= byte <= 90 { (byte + 32) as u8 } else { byte }
}

pub open spec fn whitespace(byte: u8) -> bool {
    byte == 32 || 9 <= byte <= 13
}

pub open spec fn member(field: Seq<u8>, a: int, b: int) -> bool {
    &&& 0 <= a <= b <= field.len()
    &&& (a == 0 || field[a - 1] == b',')
    &&& (b == field.len() || field[b] == b',')
    &&& forall|i: int| a <= i < b ==> #[trigger] field[i] != b','
}

pub open spec fn trimmed(token: Seq<u8>, start: int, end: int) -> bool {
    &&& 0 <= start <= end <= token.len()
    &&& (start == token.len() || start < end && !whitespace(token[start]) && !whitespace(token[end - 1]))
    &&& forall|i: int| 0 <= i < start || end <= i < token.len() ==> whitespace(#[trigger] token[i])
}

pub open spec fn matches_token(token: Seq<u8>, requested: Seq<u8>) -> bool {
    exists|start: int, end: int| #![trigger trimmed(token, start, end)] {
        &&& trimmed(token, start, end)
        &&& end - start == requested.len()
        &&& forall|i: int| 0 <= i < requested.len() ==> fold(#[trigger] token[start + i]) == fold(requested[i])
    }
}

pub open spec fn prefer_rule(field: Seq<u8>, requested: Seq<u8>, result: bool) -> bool {
    (result <==> exists|a: int, b: int| #[trigger] member(field, a, b)
        && matches_token(field.subrange(a, b), requested))
}

pub open spec fn prefer_member_rule(token: Seq<u8>, requested: Seq<u8>, result: bool) -> bool {
    result == matches_token(token, requested)
}

pub open spec fn prefer_whitespace_rule(byte: u8, result: bool) -> bool {
    result == whitespace(byte)
}

pub open spec fn prefer_case_rule(byte: u8, result: u8) -> bool {
    result == fold(byte)
}

pub open spec fn exact_prefer_token(token: Seq<u8>, requested: Seq<u8>) -> bool {
    exists|start: int, end: int| #![trigger trimmed(token, start, end)]
        trimmed(token, start, end) && token.subrange(start, end) == requested
}

pub open spec fn exact_prefer_member_rule(token: Seq<u8>, requested: Seq<u8>, result: bool) -> bool {
    &&& (result ==> exact_prefer_token(token, requested))
    &&& (exact_prefer_token(token, requested) ==> result)
}

pub open spec fn exact_prefer_field_rule(field: Seq<u8>, requested: Seq<u8>, result: bool) -> bool {
    let present = exists|a: int, b: int| #[trigger] member(field, a, b)
        && exact_prefer_token(field.subrange(a, b), requested);
    &&& (result ==> present)
    &&& (present ==> result)
}

}
