use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn provider_finality_control(scalar: char) -> bool {
    let code = scalar as u32;
    code < 32 || 127 <= code < 160
}

pub open spec fn provider_finality_identifier_rule(text: Seq<char>) -> bool {
    &&& 1 <= encode_utf8(text).len() <= 512
    &&& text.len() > 0 ==> !text[0].is_whitespace() && !text[text.len() - 1].is_whitespace()
    &&& forall |i: int| 0 <= i < text.len() ==> !provider_finality_control(#[trigger] text[i])
}

pub open spec fn provider_finality_digest_rule(bytes: Seq<u8>) -> bool {
    bytes.len() == 64
        && forall |i: int| 0 <= i < bytes.len() ==>
            48 <= #[trigger] bytes[i] <= 57 || 97 <= bytes[i] <= 102
}

}
