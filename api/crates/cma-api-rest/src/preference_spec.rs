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

}
