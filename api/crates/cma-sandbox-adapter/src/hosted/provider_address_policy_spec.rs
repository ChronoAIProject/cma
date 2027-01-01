use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn provider_text_control(scalar: char) -> bool {
    let code = scalar as u32;
    code < 32 || 127 <= code < 160
}

pub open spec fn provider_creator_prefix(
    text: Seq<char>, rest: Seq<char>, first: bool, trailing_space: bool,
) -> bool {
    let consumed = text.len() - rest.len();
    &&& 0 <= consumed <= text.len()
    &&& rest =~= text.skip(consumed)
    &&& first == (consumed == 0)
    &&& forall |i: int| 0 <= i < consumed ==> !provider_text_control(#[trigger] text[i])
    &&& consumed > 0 ==> !text[0].is_whitespace()
    &&& trailing_space == (consumed > 0 && text[consumed - 1].is_whitespace())
}

pub open spec fn provider_creator_rule(text: &str, allowed: bool) -> bool {
    allowed <==> {
        &&& 1 <= text.spec_bytes().len() <= 256
        &&& forall |i: int| 0 <= i < text@.len() ==> !provider_text_control(#[trigger] text@[i])
        &&& !text@[0].is_whitespace() && !text@[text@.len() - 1].is_whitespace()
    }
}

pub open spec fn provider_address_prefix(text: Seq<char>, rest: Seq<char>) -> bool {
    let consumed = text.len() - rest.len();
    &&& 0 <= consumed <= text.len()
    &&& rest =~= text.skip(consumed)
    &&& forall |i: int| 0 <= i < consumed ==>
        !provider_text_control(#[trigger] text[i]) && !text[i].is_whitespace()
}

pub open spec fn provider_address_text_rule(text: &str, allowed: bool) -> bool {
    let bytes = text.spec_bytes();
    allowed <==> {
        &&& 1 <= bytes.len() <= 2_048
        &&& !(bytes.len() >= 2 && bytes[0] == b'/' && bytes[1] == b'/')
        &&& forall |i: int| 0 <= i < text@.len() ==>
            !provider_text_control(#[trigger] text@[i]) && !text@[i].is_whitespace()
    }
}

}
