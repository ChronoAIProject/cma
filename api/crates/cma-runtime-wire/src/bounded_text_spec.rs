use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {
pub open spec fn control_scalar(value: char) -> bool {
    let code = value as u32;
    code < 32 || (127 <= code && code < 160)
}

pub open spec fn bounded_text_prefix(
    text: Seq<char>, rest: Seq<char>, trimmed: bool, first: bool, trailing_space: bool,
) -> bool {
    let consumed = text.len() - rest.len();
    &&& 0 <= consumed <= text.len()
    &&& rest =~= text.skip(consumed)
    &&& first == (consumed == 0)
    &&& forall |i: int| 0 <= i < consumed ==> !control_scalar(#[trigger] text[i])
    &&& trimmed && consumed > 0 ==> !text[0].is_whitespace()
    &&& trailing_space == (trimmed && consumed > 0 && text[consumed - 1].is_whitespace())
}

pub open spec fn bounded_text_rule(text: Seq<char>, maximum: usize, trimmed: bool) -> bool {
    &&& 1 <= encode_utf8(text).len() <= maximum
    &&& forall |i: int| 0 <= i < text.len() ==> !control_scalar(#[trigger] text[i])
    &&& trimmed && text.len() > 0 ==> !text[0].is_whitespace() && !text[text.len() - 1].is_whitespace()
}

pub open spec fn whitespace_prefix(text: Seq<char>, rest: Seq<char>) -> bool {
    let consumed = text.len() - rest.len();
    &&& 0 <= consumed <= text.len()
    &&& rest =~= text.skip(consumed)
    &&& forall |i: int| 0 <= i < consumed ==> (#[trigger] text[i]).is_whitespace()
}

pub open spec fn nonblank_text_rule(text: Seq<char>, result: bool) -> bool {
    result <==> exists |i: int| 0 <= i < text.len() && !(#[trigger] text[i]).is_whitespace()
}

pub open spec fn owner_text_rule(text: Seq<char>, maximum: usize, accepted: bool) -> bool {
    accepted <==> {
        &&& 0 < encode_utf8(text).len() <= maximum
        &&& forall |i: int| 0 <= i < text.len() ==> !control_scalar(#[trigger] text[i])
        &&& nonblank_text_rule(text, true)
    }
}

}
