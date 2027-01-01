use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn claim_prefix(token: Seq<u8>) -> bool {
    &&& 6 <= token.len()
    &&& token[0] == b'c' && token[1] == b'l' && token[2] == b'a'
    &&& token[3] == b'i' && token[4] == b'm' && token[5] == b':'
}

pub open spec fn token_separator(token: Seq<u8>, separator: int) -> bool {
    &&& claim_prefix(token)
    &&& 6 < separator < token.len()
    &&& token[separator] == b':'
    &&& forall |i: int| separator < i < token.len() ==> #[trigger] token[i] != b':'
}

pub open spec fn digits_start(token: Seq<u8>, separator: int) -> int {
    if separator + 1 < token.len() && token[separator + 1] == b'+' {
        separator + 2
    } else {
        separator + 1
    }
}

pub open spec fn claim_digits(token: Seq<u8>, start: int, end: int) -> bool {
    forall |i: int| start <= i < end ==> b'0' <= #[trigger] token[i] <= b'9'
}

pub open spec fn decimal_value(token: Seq<u8>, start: int, end: int) -> int
    decreases end - start,
{
    if end <= start { 0 }
    else { 10 * decimal_value(token, start, end - 1) + token[end - 1] as int - b'0' as int }
}

pub open spec fn bounded_decimal(token: Seq<u8>, start: int, end: int) -> int {
    let number = decimal_value(token, start, end);
    if number <= i64::MAX { number } else { i64::MAX as int + 1 }
}

pub open spec fn valid_claim(token: Seq<u8>, separator: int) -> bool {
    let start = digits_start(token, separator);
    &&& token_separator(token, separator)
    &&& start < token.len()
    &&& claim_digits(token, start, token.len() as int)
    &&& 0 < decimal_value(token, start, token.len() as int) <= i64::MAX
}

pub open spec fn claim_token_rule(token: Seq<u8>, result: Option<ClaimToken>) -> bool {
    match result {
        Some(result) => {
            let separator = result.separator as int;
            &&& valid_claim(token, separator)
            &&& result.fence == decimal_value(token, digits_start(token, separator), token.len() as int)
        },
        None => !(exists |separator: int| valid_claim(token, separator)),
    }
}

pub open spec fn claim_fence_rule(token: Seq<u8>, fence: Option<u64>) -> bool {
    match fence {
        Some(fence) => exists |separator: int| {
            &&& valid_claim(token, separator)
            &&& fence == decimal_value(token, digits_start(token, separator), token.len() as int)
        },
        None => !(exists |separator: int| valid_claim(token, separator)),
    }
}

} // verus!
