use crate::service_key::prefix::service_key_prefix;

verus! {

pub open spec fn visible_token_byte(byte: u8) -> bool {
    33 <= byte <= 126
}

pub open spec fn bearer_token_rule(token: Seq<u8>, require_key_prefix: bool, result: bool) -> bool {
    result == (1 <= token.len() <= 16384
        && (forall |i: int| 0 <= i < token.len() ==> visible_token_byte(#[trigger] token[i]))
        && (!require_key_prefix || service_key_prefix(token, true)))
}

pub open spec fn bearer_header_rule(header: Seq<u8>, require_key_prefix: bool, result: bool) -> bool {
    result == (header.len() >= 7 && header.take(7) =~= seq![b'B', b'e', b'a', b'r', b'e', b'r', b' ']
        && bearer_token_rule(header.skip(7), require_key_prefix, true))
}

pub open spec fn unique_bearer_suffix_rule(
    count: usize,
    header: &[u8],
    require_key_prefix: bool,
    result: Option<&[u8]>,
) -> bool {
    &&& result is Some <==> count == 1 && bearer_header_rule(header@, require_key_prefix, true)
    &&& result matches Some(token) ==> token@ == header@.skip(7)
}

}
