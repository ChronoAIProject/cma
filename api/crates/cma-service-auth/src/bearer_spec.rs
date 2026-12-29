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

}
