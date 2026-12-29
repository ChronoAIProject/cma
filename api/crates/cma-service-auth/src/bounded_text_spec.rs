verus! {

pub open spec fn text_control(scalar: char) -> bool {
    let code = scalar as u32;
    code < 32 || 127 <= code < 160
}

pub open spec fn has_nonblank(text: Seq<char>, end: int) -> bool {
    exists |i: int| 0 <= i < end && !(#[trigger] text[i]).is_whitespace()
}

pub open spec fn has_text_control(text: Seq<char>, end: int) -> bool {
    exists |i: int| 0 <= i < end && text_control(#[trigger] text[i])
}

pub open spec fn text_prefix(text: Seq<char>, rest: Seq<char>, nonblank: bool, has_control: bool) -> bool {
    let consumed = text.len() - rest.len();
    &&& 0 <= consumed <= text.len()
    &&& rest =~= text.skip(consumed)
    &&& nonblank == has_nonblank(text, consumed)
    &&& has_control == has_text_control(text, consumed)
}

pub open spec fn bounded_text_eligible(text: Seq<char>, max: usize) -> bool {
    vstd::utf8::encode_utf8(text).len() <= max && has_nonblank(text, text.len() as int)
        && !has_text_control(text, text.len() as int)
}

pub open spec fn bounded_text_rule(text: Seq<char>, max: usize, result: bool) -> bool {
    result == bounded_text_eligible(text, max)
}

}
